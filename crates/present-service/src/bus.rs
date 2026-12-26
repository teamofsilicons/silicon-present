//! How several copies of the service work as one. Postgres holds everything that counts; a copy only keeps what it can
//! read again. After a copy has stored something that people on other copies should see, it tells them with a Postgres
//! `NOTIFY`: which deck and which number, never the content. The others read the rest from the database.
//!
//! A notice may get lost (a copy stops, a connection breaks). That does no harm: every 5 seconds, before every read and
//! after a new connection, a copy compares its numbers with the stored ones (`rooms::upkeep`, `rooms::current_json`).
//!
//! `LISTEN` needs a direct connection to Postgres, not one that a pooler (PgBouncer, RDS Proxy) shares.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::postgres::{PgListener, PgNotification};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::rooms;
use crate::routes::{comments, presentations};
use crate::state::AppState;

const CHANNEL: &str = "present_live";
/// How long the listening connection may be silent before it is asked whether it still works.
const QUIET: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Notice {
    /// The deck has a change with this number.
    Update { deck: String, seq: i64 },
    /// Who is in the deck changed.
    Presence { deck: String },
    /// Title, folder or public access changed.
    Deck { deck: String },
    Thread { deck: String, thread: String },
    Deleted { deck: String },
    Presentation { id: String },
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    copy: Uuid,
    #[serde(flatten)]
    notice: Notice,
}

/// This copy's name, and what it still has to tell the others.
pub struct Bus {
    pub copy: Uuid,
    waiting: std::sync::Mutex<(HashMap<String, i64>, HashSet<Notice>)>,
    wake: Notify,
}

impl Default for Bus {
    fn default() -> Self {
        Self { copy: Uuid::new_v4(), waiting: Default::default(), wake: Notify::new() }
    }
}

impl Bus {
    /// Tells the other copies, soon. Never waits, and says the same thing only once.
    pub fn tell(&self, notice: Notice) {
        self.keep(notice);
        self.wake.notify_one();
    }

    fn keep(&self, notice: Notice) {
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        match notice {
            Notice::Update { deck, seq } => {
                let latest = waiting.0.entry(deck).or_insert(seq);
                *latest = seq.max(*latest);
            }
            other => {
                waiting.1.insert(other);
            }
        }
    }

    fn take(&self) -> Vec<Notice> {
        let (updates, others) = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(|e| e.into_inner()));
        updates.into_iter().map(|(deck, seq)| Notice::Update { deck, seq }).chain(others).collect()
    }

    /// Sends what is waiting in one query.
    pub async fn flush(&self, pool: &sqlx::PgPool) -> sqlx::Result<()> {
        let notices = self.take();
        if notices.is_empty() {
            return Ok(());
        }
        let payloads: Vec<String> = notices
            .iter()
            .filter_map(|notice| serde_json::to_string(&Envelope { copy: self.copy, notice: notice.clone() }).ok())
            .collect();
        let sent = sqlx::query("select pg_notify($1, x) from unnest($2::text[]) as x").bind(CHANNEL).bind(&payloads).execute(pool).await;
        if let Err(e) = sent {
            notices.into_iter().for_each(|n| self.keep(n));
            return Err(e);
        }
        Ok(())
    }
}

/// Tells the other copies what this one stored.
pub async fn run_sender(st: AppState) {
    loop {
        st.bus.wake.notified().await;
        while let Err(e) = st.bus.flush(&st.pool).await {
            if st.pool.is_closed() {
                return;
            }
            tracing::warn!("telling the other copies failed, trying again: {e}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// Hears what the other copies stored, on one connection of its own.
pub async fn run_listener(st: AppState) {
    while !st.pool.is_closed() {
        if let Err(e) = listen(&st).await
            && !st.pool.is_closed()
        {
            tracing::warn!("listening to the other copies stopped, connecting again: {e}");
            tokio::time::sleep(Duration::from_millis(500 + rand::random::<u64>() % 1000)).await;
        }
    }
}

async fn listen(st: &AppState) -> sqlx::Result<()> {
    let mut listener = PgListener::connect_with(&st.pool).await?;
    listener.listen(CHANNEL).await?;
    // Whatever was said before this connection is lost.
    missed_some(st).await;
    loop {
        let first = match tokio::time::timeout(QUIET, listener.try_recv()).await {
            Ok(Ok(Some(n))) => n,
            Ok(Ok(None)) => {
                missed_some(st).await;
                continue;
            }
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                let alive = tokio::time::timeout(Duration::from_secs(5), sqlx::query("select 1").execute(&mut listener)).await;
                alive.map_err(|_| sqlx::Error::Io(std::io::ErrorKind::TimedOut.into()))??;
                continue;
            }
        };
        let mut heard = Heard::default();
        heard.add(st, &first);
        // Take along what has already arrived: ten changes to one deck are read in one go.
        for _ in 0..1000 {
            match listener.try_recv().now_or_never() {
                Some(Ok(Some(n))) => heard.add(st, &n),
                Some(Ok(None)) => {
                    missed_some(st).await;
                    break;
                }
                Some(Err(e)) => return Err(e),
                None => break,
            }
        }
        heard.handle(st).await;
    }
}

#[derive(Default)]
struct Heard {
    updates: HashMap<String, i64>,
    others: HashSet<Notice>,
}

impl Heard {
    fn add(&mut self, st: &AppState, n: &PgNotification) {
        let Ok(Envelope { copy, notice }) = serde_json::from_str(n.payload()) else { return };
        match notice {
            // Not skipped when it is our own: a room that was loaded meanwhile may lack it.
            Notice::Update { deck, seq } => {
                let latest = self.updates.entry(deck).or_insert(seq);
                *latest = seq.max(*latest);
            }
            _ if copy == st.bus.copy => {}
            other => {
                self.others.insert(other);
            }
        }
    }

    async fn handle(self, st: &AppState) {
        let updates = self.updates.into_iter().map(|(deck, seq)| Notice::Update { deck, seq });
        // Three at a time: the rest of the connections stay free for requests.
        futures::stream::iter(updates.chain(self.others)).for_each_concurrent(3, |notice| handle(st, notice)).await;
    }
}

async fn handle(st: &AppState, notice: Notice) {
    let done = match &notice {
        Notice::Update { deck, seq } => match st.rooms.watched(deck).await {
            Some(room) => rooms::catch_up(st, &room, *seq).await,
            None => Ok(()),
        },
        Notice::Presence { deck } => match st.rooms.watched(deck).await {
            Some(room) => rooms::refresh_presence(st, &room).await,
            None => Ok(()),
        },
        Notice::Deck { deck } => match st.rooms.watched(deck).await {
            Some(room) => deck_event(st, deck).await.map(|data| room.send("deck", data)),
            None => Ok(()),
        },
        Notice::Thread { deck, thread } => match st.rooms.watched(deck).await {
            Some(room) => comments::thread_one(st, thread).await.map(|t| room.send("comments", json!({ "thread": t }))),
            None => Ok(()),
        },
        Notice::Deleted { deck } => {
            st.rooms.evict(deck).await;
            Ok(())
        }
        Notice::Presentation { id } => {
            presentations::publish(st, id).await;
            Ok(())
        }
    };
    if let Err(e) = done {
        tracing::warn!("following another copy failed ({notice:?}): {e}");
    }
}

/// After a break: read everything that people here are looking at again.
async fn missed_some(st: &AppState) {
    rooms::upkeep(st).await;
    for room in st.rooms.all_watched().await {
        if let Ok(data) = deck_event(st, &room.deck).await {
            room.send("deck", data);
        }
        // Without a thread, a page loads the deck's comments again.
        room.send("comments", json!({ "thread": null }));
    }
}

async fn deck_event(st: &AppState, deck: &str) -> crate::error::ApiResult<Value> {
    let d = crate::store::get_deck(st, deck).await?;
    Ok(json!({ "title": d.title, "folder": d.folder, "publicMode": d.public_mode, "requireEmail": d.public_require_email }))
}

/// Title, folder or public access changed here: `data` goes to everyone in the deck, on this copy and the others.
pub async fn deck_changed(st: &AppState, deck: &str, data: Value) {
    if let Some(room) = st.rooms.loaded(deck).await {
        room.send("deck", data);
    }
    st.bus.tell(Notice::Deck { deck: deck.to_string() });
}

/// A comment thread changed here.
pub async fn thread_changed(st: &AppState, deck: &str, thread: &Value) {
    if let Some(room) = st.rooms.loaded(deck).await {
        room.send("comments", json!({ "thread": thread }));
    }
    if let Some(id) = thread["id"].as_str() {
        st.bus.tell(Notice::Thread { deck: deck.to_string(), thread: id.to_string() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_carries_only_ids_and_numbers_and_says_things_once() {
        let bus = Bus::default();
        for seq in [3, 5, 4] {
            bus.keep(Notice::Update { deck: "d1".into(), seq });
        }
        bus.keep(Notice::Presence { deck: "d1".into() });
        bus.keep(Notice::Presence { deck: "d1".into() });
        let notices = bus.take();
        assert_eq!(notices.len(), 2);
        assert!(notices.contains(&Notice::Update { deck: "d1".into(), seq: 5 }));
        let text = serde_json::to_value(Envelope { copy: bus.copy, notice: notices[0].clone() }).unwrap();
        assert_eq!(text, json!({ "copy": bus.copy, "what": "update", "deck": "d1", "seq": 5 }));
        assert!(bus.take().is_empty());
    }
}
