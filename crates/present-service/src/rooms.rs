//! Live rooms: one in-memory Yjs document per open deck, loaded from the latest snapshot plus the updates after
//! it. Every change goes through `commit_with`, which applies it, appends it to the log (snapshotting every 200
//! updates) and broadcasts it with its author and the slides it touched.
//!
//! Several copies of the service may have a room for the same deck. The log in Postgres is the deck; a room is this
//! copy's reading of it. A change takes the deck's row lock, takes over what other copies stored, is checked against
//! that and gets the next number, all on one connection. The other copies hear its number (`bus.rs`) and read it.
//!
//! Locks are always taken in this order: a room's lock, then one database connection. Nobody who holds a connection
//! waits for a room or for a second connection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{Value, json};
use sqlx::PgConnection;
use tokio::sync::{Mutex, OnceCell, broadcast};
use uuid::Uuid;
use yrs::updates::decoder::Decode;
use yrs::{Doc, ReadTxn, Transact, Update};

use crate::bus::Notice;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub const SNAPSHOT_EVERY: i64 = 200;
pub const PRESENCE_TTL: Duration = Duration::from_secs(30);
/// People move their cursors all the time; other copies hear of it at most this often per deck.
const PRESENCE_EVERY: Duration = Duration::from_millis(100);
/// More changes than this at once are not told one by one: streams end, and clients come back for all of them together.
const MOST_AT_ONCE: usize = 100;
/// Not sent to anyone: a stream that reads it ends, and its client connects again with its state vector.
pub const RECONNECT: &str = "reconnect";

/// One server-sent event: its name and JSON data.
#[derive(Debug, Clone)]
pub struct LiveMsg {
    pub event: &'static str,
    pub data: Value,
}

#[derive(Debug, Clone)]
pub struct Presence {
    pub account: Uuid,
    pub data: Value,
    pub seen: Instant,
    /// When Postgres says it was seen (microseconds); 0 = only this copy knows it.
    stored: i64,
    /// Counts what this copy received for the session and has not stored yet; 0 = everything is stored.
    unsaved: u64,
}

pub struct RoomState {
    pub doc: Doc,
    pub seq: i64,
    pub json: Value,
}

pub struct Room {
    pub deck: String,
    pub state: Mutex<RoomState>,
    pub presence: Mutex<HashMap<String, Presence>>,
    saving_presence: AtomicBool,
    pub tx: broadcast::Sender<LiveMsg>,
    pub last_used: std::sync::Mutex<Instant>,
}

impl Room {
    pub fn send(&self, event: &'static str, data: Value) {
        let _ = self.tx.send(LiveMsg { event, data });
    }

    /// Whether someone on this copy is listening.
    pub fn is_watched(&self) -> bool {
        self.tx.receiver_count() > 0
    }

    fn touch(&self) {
        if let Ok(mut t) = self.last_used.lock() {
            *t = Instant::now();
        }
    }
}

#[derive(Default)]
pub struct Rooms {
    map: Mutex<HashMap<String, Arc<OnceCell<Arc<Room>>>>>,
}

/// The deck's newest version, as stored.
async fn stored_seq(st: &AppState, deck: &str) -> ApiResult<i64> {
    sqlx::query_scalar("select seq from decks where id = $1")
        .bind(deck)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(|| crate::store::deck_not_found(deck))
}

async fn load(st: &AppState, deck: &str) -> ApiResult<Arc<Room>> {
    let seq = stored_seq(st, deck).await?;
    let doc = crate::store::doc_at(st, deck, seq).await?;
    let json = present_deck::doc_to_json(&doc);
    let (tx, _) = broadcast::channel(1024);
    Ok(Arc::new(Room {
        deck: deck.to_string(),
        state: Mutex::new(RoomState {
            doc,
            seq,
            json,
        }),
        presence: Mutex::new(HashMap::new()),
        saving_presence: AtomicBool::new(false),
        tx,
        last_used: std::sync::Mutex::new(Instant::now()),
    }))
}

impl Rooms {
    pub async fn get(&self, st: &AppState, deck: &str) -> ApiResult<Arc<Room>> {
        let cell = {
            let mut map = self.map.lock().await;
            map.entry(deck.to_string())
                .or_insert_with(|| Arc::new(OnceCell::new()))
                .clone()
        };
        let room = cell.get_or_try_init(|| load(st, deck)).await;
        match room {
            Ok(r) => {
                r.touch();
                Ok(r.clone())
            }
            Err(e) => {
                self.map.lock().await.remove(deck);
                Err(e)
            }
        }
    }

    /// The room if it is loaded (to broadcast without loading a deck nobody has open).
    pub async fn loaded(&self, deck: &str) -> Option<Arc<Room>> {
        let map = self.map.lock().await;
        map.get(deck).and_then(|c| c.get().cloned())
    }

    /// The room if someone on this copy is listening.
    pub async fn watched(&self, deck: &str) -> Option<Arc<Room>> {
        self.loaded(deck).await.filter(|room| room.is_watched())
    }

    pub async fn all_watched(&self) -> Vec<Arc<Room>> {
        self.all().await.into_iter().filter(|room| room.is_watched()).collect()
    }

    pub async fn evict(&self, deck: &str) {
        self.map.lock().await.remove(deck);
    }

    /// Drops rooms nobody is connected to and nobody used for `idle`.
    pub async fn sweep(&self, idle: Duration) {
        let mut map = self.map.lock().await;
        map.retain(|_, cell| match cell.get() {
            Some(room) => {
                room.is_watched()
                    || room
                        .last_used
                        .lock()
                        .map(|t| t.elapsed() < idle)
                        .unwrap_or(true)
            }
            None => true,
        });
    }

    pub async fn all(&self) -> Vec<Arc<Room>> {
        self.map
            .lock()
            .await
            .values()
            .filter_map(|c| c.get().cloned())
            .collect()
    }
}

/// One stored change that this copy had not read yet.
#[derive(sqlx::FromRow)]
struct Stored {
    seq: i64,
    data: Vec<u8>,
    author: Uuid,
    origin: String,
    summary: Option<String>,
    touched: Vec<String>,
    session: Option<String>,
}

/// What a room took over from the log and still has to tell its listeners.
struct TakenOver<'a> {
    room: &'a Room,
    changes: Vec<(Uuid, Value)>,
    /// Too much, or not readable change by change: listeners come back for the whole of it.
    reconnect: bool,
}

impl<'a> TakenOver<'a> {
    fn new(room: &'a Room) -> Self {
        Self { room, changes: vec![], reconnect: false }
    }
}

/// The room has these changes already, so nobody would tell its listeners later. Whatever stops in between, such as a
/// reader who hangs up, they come back for the whole deck.
impl Drop for TakenOver<'_> {
    fn drop(&mut self) {
        if self.reconnect || !self.changes.is_empty() {
            self.room.send(RECONNECT, Value::Null);
        }
    }
}

/// Brings `s` up to version `to` with what other copies stored.
async fn take_over(conn: &mut PgConnection, s: &mut RoomState, taken: &mut TakenOver<'_>, to: i64) -> ApiResult<()> {
    let deck = taken.room.deck.as_str();
    if s.seq >= to {
        return Ok(());
    }
    let rows: Vec<Stored> = sqlx::query_as(
        "select seq, data, author, origin, summary, touched, session from deck_updates
         where deck = $1 and seq > $2 and seq <= $3 order by seq limit $4",
    )
    .bind(deck)
    .bind(s.seq)
    .bind(to)
    .bind(MOST_AT_ONCE as i64 + 1)
    .fetch_all(&mut *conn)
    .await?;
    let whole = rows.len() <= MOST_AT_ONCE && rows.last().is_some_and(|r| r.seq == to) && rows.len() as i64 == to - s.seq;
    if !whole || !apply_all(s, rows, taken) {
        taken.reconnect = true;
        s.doc = crate::store::doc_at_on(conn, deck, to).await?;
        s.json = present_deck::doc_to_json(&s.doc);
        s.seq = to;
    }
    Ok(())
}

/// Applies stored changes in order. False when one doesn't fit, and then the document has to be read again.
fn apply_all(s: &mut RoomState, rows: Vec<Stored>, taken: &mut TakenOver<'_>) -> bool {
    for r in rows {
        let applied = Update::decode_v1(&r.data).is_ok_and(|update| s.doc.transact_mut().apply_update(update).is_ok());
        if !applied || has_pending(&s.doc) {
            return false;
        }
        let after = present_deck::doc_to_json(&s.doc);
        let summary = r.summary.unwrap_or_else(|| present_deck::summarize(&present_deck::diff(&s.json, &after)));
        s.json = after;
        s.seq = r.seq;
        taken.changes.push((
            r.author,
            json!({
                "update": b64(&r.data),
                "version": r.seq,
                "origin": r.origin,
                "summary": summary,
                "touched": r.touched,
                "session": r.session,
            }),
        ));
    }
    true
}

/// Tells this copy's listeners what the room took over. Call it with the room's lock still held (so that changes keep
/// their order) and without a database connection.
async fn announce(st: &AppState, mut taken: TakenOver<'_>) {
    if !taken.room.is_watched() {
        taken.changes.clear();
        return;
    }
    if taken.reconnect || taken.changes.is_empty() {
        return;
    }
    let authors: Vec<Uuid> = taken.changes.iter().map(|c| c.0).collect();
    // A name that Accounts is slow to give must not hold up the deck.
    let shown = tokio::time::timeout(Duration::from_secs(2), crate::accounts::accounts_json(st, &authors)).await.unwrap_or_default();
    for (author, mut data) in std::mem::take(&mut taken.changes) {
        data["author"] = shown.get(&author).cloned().unwrap_or_else(|| crate::accounts::unknown_json(st, author));
        taken.room.send("update", data);
    }
}

/// Reads what other copies stored, up to version `to`, and tells this copy's listeners.
pub async fn catch_up(st: &AppState, room: &Room, to: i64) -> ApiResult<()> {
    let mut s = room.state.lock().await;
    if s.seq >= to {
        return Ok(());
    }
    let mut taken = TakenOver::new(room);
    {
        let mut conn = st.pool.acquire().await?;
        take_over(&mut conn, &mut s, &mut taken, to).await?;
    }
    announce(st, taken).await;
    Ok(())
}

/// The deck's room, holding at least what was stored when this was called.
pub async fn current(st: &AppState, deck: &str) -> ApiResult<Arc<Room>> {
    let room = st.rooms.get(st, deck).await?;
    let stored = stored_seq(st, deck).await?;
    catch_up(st, &room, stored).await?;
    Ok(room)
}

/// The deck's current version and JSON (without id/title/version).
pub async fn current_json(st: &AppState, deck: &str) -> ApiResult<(i64, Value)> {
    let room = current(st, deck).await?;
    let s = room.state.lock().await;
    Ok((s.seq, s.json.clone()))
}

/// The result of a commit.
#[derive(Debug, Clone)]
pub struct Commit {
    pub version: i64,
    /// False when the update changed nothing (a retry of something already applied): nothing was logged.
    pub changed: bool,
    pub touched: Vec<String>,
    pub summary: String,
}

pub struct CommitInfo<'a> {
    pub author: Uuid,
    pub origin: &'a str,
    /// An explicit summary (ops); None = summarize the diff.
    pub summary: Option<String>,
    pub session: Option<String>,
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn unb64(s: &str, what: &str) -> ApiResult<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| {
            ApiError::bad_request(
                "invalid_base64",
                format!("`{what}` isn't valid base64."),
                format!("Send `{what}` as standard base64 (with padding)."),
            )
        })
}

fn has_pending(doc: &Doc) -> bool {
    let txn = doc.transact();
    let store = txn.store();
    store.pending_update().is_some() || store.pending_ds().is_some()
}

/// Runs `f` on the newest document, with the deck locked for every copy; `f` returns a Yjs update (relative to that
/// document), which is then applied, logged and broadcast as one change.
pub async fn commit_with<T>(
    st: &AppState,
    deck: &str,
    info: CommitInfo<'_>,
    f: impl FnOnce(&Doc) -> ApiResult<(Vec<u8>, T)>,
) -> ApiResult<(Commit, T)> {
    let author_json = crate::accounts::account_json(st, info.author).await;
    let room = st.rooms.get(st, deck).await?;
    let mut s = room.state.lock().await;
    let mut taken = TakenOver::new(&room);
    let result = {
        let mut tx = st.pool.begin().await?;
        match prepare(&mut tx, &mut s, &mut taken, &info, f).await {
            Ok((Some(next), commit, extra)) => match tx.commit().await {
                Ok(()) => Ok((Some(next), commit, extra)),
                Err(e) => Err(not_saved(e)),
            },
            // Nothing to store, or refused: let the deck go at once.
            other => {
                let _ = tx.rollback().await;
                other
            }
        }
    };
    // What other copies stored came first, whatever happened to this change.
    announce(st, taken).await;
    let (next, commit, extra) = result?;
    // Publish only durable state. Existing waiters and live streams keep the same Room, even on refusal or I/O failure.
    if let Some(Next { doc, json, update }) = next {
        s.doc = doc;
        s.seq = commit.version;
        s.json = json;
        room.send(
            "update",
            json!({
                "update": b64(&update),
                "author": author_json,
                "version": commit.version,
                "origin": info.origin,
                "summary": commit.summary,
                "touched": commit.touched,
                "session": info.session,
            }),
        );
        st.bus.tell(Notice::Update { deck: deck.to_string(), seq: commit.version });
    }
    Ok((commit, extra))
}

/// The room's state once a change is stored.
struct Next {
    doc: Doc,
    json: Value,
    update: Vec<u8>,
}

fn not_saved(e: sqlx::Error) -> ApiError {
    ApiError::internal(format!("saving the change failed: {e}"))
}

/// Everything of a change that happens while the deck's row is locked, on one connection. Nothing is committed here.
async fn prepare<T>(
    conn: &mut PgConnection,
    s: &mut RoomState,
    taken: &mut TakenOver<'_>,
    info: &CommitInfo<'_>,
    f: impl FnOnce(&Doc) -> ApiResult<(Vec<u8>, T)>,
) -> ApiResult<(Option<Next>, Commit, T)> {
    let deck = taken.room.deck.as_str();
    // Copies change a deck one after the other. This lock doesn't hold up comments, files and others that only point to
    // the deck. A copy that hangs with the lock loses it after 15 seconds (`pool` in lib.rs).
    let stored: i64 = sqlx::query_scalar("select seq from decks where id = $1 for no key update")
        .bind(deck)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| crate::store::deck_not_found(deck))?;
    take_over(conn, s, taken, stored).await?;
    let (update, extra) = f(&s.doc)?;
    let decoded = Update::decode_v1(&update).map_err(|e| {
        ApiError::bad_request(
            "invalid_update",
            format!("The Yjs update couldn't be decoded: {e}."),
            "Send a Yjs v1 update (Y.encodeStateAsUpdate), base64 encoded.",
        )
    })?;
    // Trial on a clone: malformed UTF-16 edits must never mutate the live room or its history.
    let trial = present_deck::clone_doc(&s.doc);
    let splits = yrs::utf16_boundary::split_count();
    let trial_result = trial.transact_mut().apply_update(decoded);
    if yrs::utf16_boundary::split_count() != splits {
        return Err(ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_update",
            "The update cuts a character in two.",
            "Resync the deck and edit whole Unicode characters.",
        ));
    }
    trial_result.map_err(|e| {
        ApiError::bad_request(
            "invalid_update",
            format!("The Yjs update couldn't be applied: {e}."),
            "Resync the deck.",
        )
    })?;
    if has_pending(&trial) {
        return Err(ApiError::conflict(
            "update_needs_history",
            "The update builds on changes this deck doesn't have, so it wasn't applied.",
            "Reconnect to GET /v1/decks/{id}/live with your state vector, then send Y.encodeStateAsUpdate(doc, serverStateVector).",
        ));
    }
    let before_sv = s.doc.transact().state_vector();
    let after_sv = trial.transact().state_vector();
    let after = present_deck::doc_to_json(&trial);
    if after_sv == before_sv && after == s.json {
        let unchanged = Commit { version: s.seq, changed: false, touched: vec![], summary: String::new() };
        return Ok((None, unchanged, extra));
    }
    let d = present_deck::diff(&s.json, &after);
    let touched = d.touched();
    // Only explicit summaries (ops, restore, undo, import) are stored; automatic ones are recomputed per version.
    let explicit = info.summary.clone().filter(|x| !x.trim().is_empty());
    let summary = explicit.clone().unwrap_or_else(|| present_deck::summarize(&d));
    let seq = s.seq + 1;
    sqlx::query("insert into deck_updates (deck, seq, data, author, origin, summary, touched, session) values ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(deck)
        .bind(seq)
        .bind(&update)
        .bind(info.author)
        .bind(info.origin)
        .bind(&explicit)
        .bind(&touched)
        .bind(info.session.as_deref().filter(|x| x.len() <= 100))
        .execute(&mut *conn)
        .await
        .map_err(not_saved)?;
    sqlx::query("update decks set seq = $2, updated_at = now(), search_text = $3 where id = $1")
        .bind(deck)
        .bind(seq)
        .bind(crate::store::search_text(&after))
        .execute(&mut *conn)
        .await
        .map_err(not_saved)?;
    if seq % SNAPSHOT_EVERY == 0 {
        sqlx::query("insert into deck_snapshots (deck, seq, data) values ($1, $2, $3) on conflict do nothing")
            .bind(deck)
            .bind(seq)
            .bind(present_deck::encode_doc(&trial))
            .execute(&mut *conn)
            .await
            .map_err(not_saved)?;
    }
    let commit = Commit { version: seq, changed: true, touched, summary };
    Ok((Some(Next { doc: trial, json: after, update }), commit, extra))
}

/// Applies a client's Yjs update.
pub async fn commit_update(
    st: &AppState,
    deck: &str,
    update: Vec<u8>,
    info: CommitInfo<'_>,
) -> ApiResult<Commit> {
    Ok(commit_with(st, deck, info, |_| Ok((update, ()))).await?.0)
}

/// The colour a Carbon or Silicon shows up in, stable per account.
pub fn presence_color(uuid: Uuid) -> &'static str {
    const COLORS: [&str; 10] = [
        "#e5484d", "#2f5bea", "#12a594", "#e8743b", "#8e4ec6", "#d6409f", "#0091ff", "#46a758",
        "#f76b15", "#6e56cf",
    ];
    let b = uuid.as_bytes();
    COLORS[(b[0] as usize + b[15] as usize) % COLORS.len()]
}

// ---------------------------------------------------------------- who is here

/// One person's entry in `live_presence`. Its age is measured by Postgres, so the copies' clocks don't matter.
#[derive(sqlx::FromRow)]
struct PresenceRow {
    deck: String,
    session: String,
    account: Uuid,
    data: Value,
    seen: i64,
    age: f64,
}

async fn presence_rows(st: &AppState, decks: &[String]) -> ApiResult<Vec<PresenceRow>> {
    Ok(sqlx::query_as(
        "select deck, session, account, data, (extract(epoch from seen_at) * 1000000)::bigint as seen,
                greatest(extract(epoch from now() - seen_at), 0)::float8 as age
         from live_presence where deck = any($1) and seen_at > now() - make_interval(secs => $2)",
    )
    .bind(decks)
    .bind(PRESENCE_TTL.as_secs_f64())
    .fetch_all(&st.pool)
    .await?)
}

/// Takes over who is in the deck according to Postgres, and tells listeners what is new.
fn take_presence(room: &Room, here: &mut HashMap<String, Presence>, rows: Vec<PresenceRow>) {
    let mut there = HashSet::new();
    for r in rows {
        there.insert(r.session.clone());
        // What this copy received and has not stored yet is newer than any row.
        if here.get(&r.session).is_some_and(|p| p.unsaved > 0 || p.stored >= r.seen) {
            continue;
        }
        let seen = Instant::now().checked_sub(Duration::from_secs_f64(r.age)).unwrap_or_else(Instant::now);
        room.send("presence", r.data.clone());
        here.insert(r.session, Presence { account: r.account, data: r.data, seen, stored: r.seen, unsaved: 0 });
    }
    here.retain(|session, p| {
        let stays = p.unsaved > 0 || there.contains(session);
        if !stays {
            room.send("presence_left", json!({ "session": session }));
        }
        stays
    });
}

pub async fn refresh_presence(st: &AppState, room: &Room) -> ApiResult<()> {
    let mut here = room.presence.lock().await;
    let rows = presence_rows(st, std::slice::from_ref(&room.deck)).await?;
    take_presence(room, &mut here, rows);
    Ok(())
}

/// A heartbeat of one session: shown here at once, and to the other copies within a tenth of a second.
pub async fn put_presence(st: &AppState, deck: &str, session: &str, account: Uuid, data: Value) -> ApiResult<()> {
    let room = st.rooms.get(st, deck).await?;
    {
        let mut here = room.presence.lock().await;
        if !here.contains_key(session) {
            // New to this copy, but perhaps not to the others.
            let rows = presence_rows(st, std::slice::from_ref(&room.deck)).await?;
            take_presence(&room, &mut here, rows);
        }
        match here.get(session) {
            Some(p) if p.account != account => {
                return Err(ApiError::forbidden("session_taken", "That presence session belongs to someone else.", "Use your own random session id."));
            }
            None if here.len() >= 256 || here.values().filter(|p| p.account == account).count() >= 8 => {
                return Err(ApiError::new(
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    "presence_limit",
                    "There are too many active presence sessions.",
                    "Reuse your tab's session id, or wait for old sessions to expire.",
                ));
            }
            _ => {}
        }
        let (stored, unsaved) = here.get(session).map_or((0, 0), |p| (p.stored, p.unsaved));
        here.insert(session.to_string(), Presence { account, data: data.clone(), seen: Instant::now(), stored, unsaved: unsaved + 1 });
        room.send("presence", data);
    }
    if !room.saving_presence.swap(true, Ordering::AcqRel) {
        tokio::spawn(save_presence(st.clone(), room));
    }
    Ok(())
}

/// Stores what this copy received, all sessions of a deck together, until nothing is left. One of these runs per room.
async fn save_presence(st: AppState, room: Arc<Room>) {
    let mut failures = 0;
    loop {
        let waiting: Vec<(String, Presence)> = {
            let here = room.presence.lock().await;
            let waiting: Vec<_> = here.iter().filter(|(_, p)| p.unsaved > 0).map(|(k, p)| (k.clone(), p.clone())).collect();
            if waiting.is_empty() || failures >= 3 {
                // Still under the lock: whoever adds something next starts this again.
                room.saving_presence.store(false, Ordering::Release);
                return;
            }
            waiting
        };
        let started = Instant::now();
        let stored: sqlx::Result<Vec<(String, i64)>> = sqlx::query_as(
            "insert into live_presence as p (deck, session, account, data, copy, seen_at)
             select $1, x.session, x.account, x.data, $2, clock_timestamp() - make_interval(secs => x.age)
             from unnest($3::text[], $4::uuid[], $5::jsonb[], $6::float8[]) as x (session, account, data, age)
             on conflict (deck, session) do update set data = excluded.data, copy = excluded.copy, seen_at = excluded.seen_at
               where (p.account = excluded.account or p.seen_at < now() - interval '30 seconds') and p.seen_at <= excluded.seen_at
             returning session, (extract(epoch from seen_at) * 1000000)::bigint",
        )
        .bind(&room.deck)
        .bind(st.bus.copy)
        .bind(waiting.iter().map(|w| w.0.clone()).collect::<Vec<_>>())
        .bind(waiting.iter().map(|w| w.1.account).collect::<Vec<_>>())
        .bind(waiting.iter().map(|w| w.1.data.clone()).collect::<Vec<_>>())
        .bind(waiting.iter().map(|w| w.1.seen.elapsed().as_secs_f64()).collect::<Vec<_>>())
        .fetch_all(&st.pool)
        .await;
        match stored {
            Ok(stored) => {
                failures = 0;
                let stored: HashMap<_, _> = stored.into_iter().collect();
                let mut here = room.presence.lock().await;
                for (session, was) in waiting {
                    if let Some(p) = here.get_mut(&session)
                        && p.unsaved == was.unsaved
                    {
                        // Not stored = another copy has something newer, which the next look brings.
                        p.unsaved = 0;
                        p.stored = stored.get(&session).copied().unwrap_or(p.stored);
                    }
                }
                drop(here);
                st.bus.tell(Notice::Presence { deck: room.deck.clone() });
            }
            Err(e) => {
                failures += 1;
                tracing::warn!("storing who is in a deck failed: {e}");
            }
        }
        tokio::time::sleep(PRESENCE_EVERY.saturating_sub(started.elapsed())).await;
    }
}

/// A session's stream ended: it leaves, on every copy.
pub async fn leave(st: &AppState, deck: &str, session: &str, account: Uuid) {
    if let Some(room) = st.rooms.loaded(deck).await {
        let mut here = room.presence.lock().await;
        if here.get(session).is_some_and(|p| p.account == account) {
            here.remove(session);
            room.send("presence_left", json!({ "session": session }));
        }
    }
    let gone = sqlx::query("delete from live_presence where deck = $1 and session = $2 and account = $3")
        .bind(deck)
        .bind(session)
        .bind(account)
        .execute(&st.pool)
        .await;
    if gone.is_ok_and(|r| r.rows_affected() > 0) {
        st.bus.tell(Notice::Presence { deck: deck.to_string() });
    }
}

/// Removes presence that hasn't had a heartbeat for 30 s, telling everyone in the room.
async fn expire_presence(st: &AppState) {
    for room in st.rooms.all().await {
        room.presence.lock().await.retain(|session, p| {
            let stays = p.seen.elapsed() <= PRESENCE_TTL;
            if !stays {
                room.send("presence_left", json!({ "session": session }));
            }
            stays
        });
    }
}

// ---------------------------------------------------------------- upkeep

/// Compares what people on this copy are looking at with Postgres, in case a notice got lost. Two small queries for all
/// open decks together, and none when nobody is here.
pub async fn upkeep(st: &AppState) {
    expire_presence(st).await;
    let mut watched = st.rooms.all_watched().await;
    if watched.is_empty() {
        return;
    }
    // Always in the same order, because two of these may run at once and each takes several locks below.
    watched.sort_by(|a, b| a.deck.cmp(&b.deck));
    let ids: Vec<String> = watched.iter().map(|r| r.deck.clone()).collect();
    let stored: sqlx::Result<Vec<(String, i64)>> = sqlx::query_as("select id, seq from decks where id = any($1)").bind(&ids).fetch_all(&st.pool).await;
    match stored {
        Ok(stored) => {
            let stored: HashMap<_, _> = stored.into_iter().collect();
            for room in &watched {
                match stored.get(&room.deck) {
                    Some(seq) => {
                        if let Err(e) = catch_up(st, room, *seq).await {
                            tracing::warn!("catching up with a deck failed: {e}");
                        }
                    }
                    // Deleted. Its streams end at their next access check.
                    None => st.rooms.evict(&room.deck).await,
                }
            }
        }
        Err(e) => tracing::warn!("comparing open decks failed: {e}"),
    }
    // Held while reading: otherwise someone whose first heartbeat is stored in between would seem to have left.
    let mut here = Vec::with_capacity(watched.len());
    for room in &watched {
        here.push((room, room.presence.lock().await));
    }
    match presence_rows(st, &ids).await {
        Ok(rows) => {
            let mut by_deck: HashMap<String, Vec<PresenceRow>> = HashMap::new();
            for r in rows {
                by_deck.entry(r.deck.clone()).or_default().push(r);
            }
            for (room, here) in &mut here {
                take_presence(room, here, by_deck.remove(&room.deck).unwrap_or_default());
            }
        }
        Err(e) => tracing::warn!("comparing who is in open decks failed: {e}"),
    }
}

/// Entries of copies that stopped, and tickets that ended unused.
async fn clean(st: &AppState) {
    for query in [
        "delete from live_presence where seen_at < now() - interval '2 minutes'",
        "delete from browser_tickets where ends_at < now()",
    ] {
        if let Err(e) = sqlx::query(query).execute(&st.pool).await {
            tracing::warn!("cleaning up failed: {e}");
        }
    }
}

/// Background upkeep: a look every 5 s, idle rooms dropped after 10 minutes, old entries every 5 minutes.
pub async fn run_upkeep(st: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n: u64 = 0;
    loop {
        tick.tick().await;
        if st.pool.is_closed() {
            return;
        }
        upkeep(&st).await;
        crate::routes::presentations::upkeep(&st).await;
        n += 1;
        if n.is_multiple_of(12) {
            st.rooms.sweep(Duration::from_secs(600)).await;
        }
        if n.is_multiple_of(60) {
            clean(&st).await;
        }
    }
}
