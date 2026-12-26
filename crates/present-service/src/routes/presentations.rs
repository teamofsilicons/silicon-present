//! Presenting: anyone who can view a deck can present it; followers (view access, or a public deck) see the
//! presenter's slide live over SSE (`state`, then `ended`).
//!
//! The row in Postgres is the presentation. Presenter and followers may be connected to different copies of the service:
//! every copy reads the row again when it hears of a change (bus.rs), and every 5 seconds in case it heard nothing.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

use crate::access::{self, Need, Role};
use crate::auth::{Caller, MaybeCaller};
use crate::error::{ApiError, ApiResult};
use crate::extract::JsonBody;
use crate::rooms::LiveMsg;
use crate::state::AppState;
use crate::store::{ts, ts_opt};

#[derive(sqlx::FromRow, Clone)]
struct PresRow {
    id: String,
    deck: String,
    presenter: Uuid,
    slide: Option<String>,
    step: i32,
    started_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    ended_at: Option<OffsetDateTime>,
}

const COLUMNS: &str = "id, deck, presenter, slide, step, started_at, updated_at, ended_at";

async fn pres_json(st: &AppState, p: &PresRow) -> Value {
    let (_, live) = crate::rooms::current_json(st, &p.deck).await.unwrap_or((0, Value::Null));
    let number = p.slide.as_ref().and_then(|s| live["slides"].as_array()?.iter().position(|x| x["id"] == s.as_str()).map(|i| i + 1));
    json!({
        "id": p.id,
        "deck": p.deck,
        "presenter": crate::accounts::account_json(st, p.presenter).await,
        "slide": p.slide,
        "slideNumber": number,
        "step": p.step,
        "startedAt": ts(p.started_at),
        "updatedAt": ts(p.updated_at),
        "endedAt": ts_opt(p.ended_at),
        "followUrl": format!("{}/p/{}", st.cfg.web_url, p.id),
    })
}

/// When a presentation last changed and whether it ended: enough to tell that a row is news.
type Mark = (OffsetDateTime, Option<OffsetDateTime>);

/// Who on this copy follows one presentation, and what they were told last.
pub struct Channel {
    tx: broadcast::Sender<LiveMsg>,
    told: Mutex<Option<Mark>>,
}

/// The presentations that someone on this copy follows.
pub type Followers = Mutex<HashMap<String, Arc<Channel>>>;

async fn channel(st: &AppState, id: &str) -> Arc<Channel> {
    let mut map = st.presentations.lock().await;
    map.entry(id.to_string()).or_insert_with(|| Arc::new(Channel { tx: broadcast::channel(64).0, told: Mutex::new(None) })).clone()
}

/// Tells this copy's followers where the presentation is now, if they don't know yet.
pub(crate) async fn publish(st: &AppState, id: &str) {
    let Some(channel) = st.presentations.lock().await.get(id).cloned() else { return };
    // One after the other, each reading the row anew: followers never go back to an older slide.
    let mut told = channel.told.lock().await;
    let ended = || LiveMsg { event: "ended", data: json!({ "id": id }) };
    let (mark, msg) = match load(st, id).await {
        Ok(p) if *told == Some((p.updated_at, p.ended_at)) => return,
        Ok(p) if p.ended_at.is_some() => (Some((p.updated_at, p.ended_at)), ended()),
        Ok(p) => (Some((p.updated_at, p.ended_at)), LiveMsg { event: "state", data: pres_json(st, &p).await }),
        // Deleted together with its deck.
        Err(e) if e.status == StatusCode::NOT_FOUND => (None, ended()),
        Err(_) => return,
    };
    *told = mark;
    let over = msg.event == "ended";
    let _ = channel.tx.send(msg);
    if over {
        st.presentations.lock().await.remove(id);
    }
}

/// Changed here: tells the followers on this copy and on the others.
async fn changed(st: &AppState, id: &str) {
    publish(st, id).await;
    st.bus.tell(crate::bus::Notice::Presentation { id: id.to_string() });
}

/// Compares what followers here were told with Postgres, in case a notice got lost, and forgets what nobody follows.
pub(crate) async fn upkeep(st: &AppState) {
    let followed: Vec<(String, Arc<Channel>)> = {
        let mut map = st.presentations.lock().await;
        map.retain(|_, c| c.tx.receiver_count() > 0 || Arc::strong_count(c) > 1);
        map.iter().map(|(id, c)| (id.clone(), c.clone())).collect()
    };
    if followed.is_empty() {
        return;
    }
    let ids: Vec<&str> = followed.iter().map(|f| f.0.as_str()).collect();
    let rows: sqlx::Result<Vec<(String, OffsetDateTime, Option<OffsetDateTime>)>> =
        sqlx::query_as("select id, updated_at, ended_at from presentations where id = any($1)").bind(&ids).fetch_all(&st.pool).await;
    let Ok(rows) = rows else { return };
    let stored: HashMap<String, Mark> = rows.into_iter().map(|(id, updated, ended)| (id, (updated, ended))).collect();
    for (id, channel) in &followed {
        let told = *channel.told.lock().await;
        if told != stored.get(id).copied() {
            publish(st, id).await;
        }
    }
}

async fn load(st: &AppState, id: &str) -> ApiResult<PresRow> {
    sqlx::query_as(sql!("select {COLUMNS} from presentations where id = $1"))
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(|| ApiError::not_found("presentation_not_found", format!("There is no presentation `{id}`."), "Check the follow link; the presenter may have started a new one."))
}

/// The deck a presentation shows.
pub(crate) async fn deck_of(st: &AppState, id: &str) -> ApiResult<String> {
    Ok(load(st, id).await?.deck)
}

#[derive(Deserialize)]
pub struct StartBody {
    slide: Option<String>,
}

pub async fn start(State(st): State<AppState>, caller: Caller, Path(id): Path<String>, JsonBody(body): JsonBody<StartBody>) -> ApiResult<Response> {
    access::deck_for(&st, &id, Some(caller.uuid), Need::View).await?;
    let (_, live) = crate::rooms::current_json(&st, &id).await?;
    let slides = live["slides"].as_array().cloned().unwrap_or_default();
    let slide = match body.slide {
        Some(s) => {
            if !slides.iter().any(|x| x["id"] == s.as_str()) {
                return Err(ApiError::not_found("slide_not_found", format!("There is no slide `{s}` in this deck."), "Read the deck to get its slide ids."));
            }
            Some(s)
        }
        None => slides.iter().find(|s| s["skipped"] != true).or(slides.first()).and_then(|s| s["id"].as_str().map(String::from)),
    };
    let p: PresRow = sqlx::query_as(sql!("insert into presentations (id, deck, presenter, slide) values ($1, $2, $3, $4) returning {COLUMNS}"))
        .bind(crate::ids::new_id())
        .bind(&id)
        .bind(caller.uuid)
        .bind(&slide)
        .fetch_one(&st.pool)
        .await?;
    Ok((StatusCode::CREATED, Json(pres_json(&st, &p).await)).into_response())
}

pub async fn list_for_deck(State(st): State<AppState>, caller: MaybeCaller, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    access::deck_for(&st, &id, caller.uuid(), Need::View).await?;
    let rows: Vec<PresRow> = sqlx::query_as(sql!("select {COLUMNS} from presentations where deck = $1 and ended_at is null order by started_at desc"))
        .bind(&id)
        .fetch_all(&st.pool)
        .await?;
    let mut out = Vec::new();
    for p in &rows {
        out.push(pres_json(&st, p).await);
    }
    Ok(Json(json!({ "presentations": out })))
}

pub async fn get(State(st): State<AppState>, caller: MaybeCaller, Path(pid): Path<String>) -> ApiResult<Json<Value>> {
    let p = load(&st, &pid).await?;
    access::deck_for(&st, &p.deck, caller.uuid(), Need::View).await?;
    Ok(Json(pres_json(&st, &p).await))
}

#[derive(Deserialize)]
pub struct MoveBody {
    slide: Option<String>,
    step: Option<i32>,
}

pub async fn update(State(st): State<AppState>, caller: Caller, Path(pid): Path<String>, JsonBody(body): JsonBody<MoveBody>) -> ApiResult<Json<Value>> {
    let p = load(&st, &pid).await?;
    access::deck_for(&st, &p.deck, Some(caller.uuid), Need::View).await?;
    if p.presenter != caller.uuid {
        return Err(ApiError::forbidden("not_the_presenter", "Only the presenter can move a presentation.", "Start your own presentation to present."));
    }
    if p.ended_at.is_some() {
        return Err(ApiError::conflict("presentation_ended", "This presentation has ended.", "Start a new one."));
    }
    let slide = body.slide.or(p.slide.clone());
    if let Some(s) = &slide {
        let (_, live) = crate::rooms::current_json(&st, &p.deck).await?;
        if !live["slides"].as_array().into_iter().flatten().any(|x| x["id"] == s.as_str()) {
            return Err(ApiError::not_found("slide_not_found", format!("There is no slide `{s}` in this deck."), "Read the deck to get its slide ids."));
        }
    }
    let step = body.step.unwrap_or(0).max(0);
    let p: PresRow = sqlx::query_as(sql!("update presentations set slide = $2, step = $3, updated_at = now() where id = $1 returning {COLUMNS}"))
        .bind(&pid)
        .bind(&slide)
        .bind(step)
        .fetch_one(&st.pool)
        .await?;
    changed(&st, &pid).await;
    Ok(Json(pres_json(&st, &p).await))
}

pub async fn stop(State(st): State<AppState>, caller: Caller, Path(pid): Path<String>) -> ApiResult<Response> {
    let p = load(&st, &pid).await?;
    let (_, a) = access::deck_for(&st, &p.deck, Some(caller.uuid), Need::View).await?;
    if p.presenter != caller.uuid && a.role < Role::Owner {
        return Err(ApiError::forbidden("not_the_presenter", "Only the presenter (or the deck's owner) can stop a presentation.", "Ask the presenter to stop it."));
    }
    if p.ended_at.is_none() {
        sqlx::query("update presentations set ended_at = now(), updated_at = now() where id = $1").bind(&pid).execute(&st.pool).await?;
        changed(&st, &pid).await;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn live(State(st): State<AppState>, caller: MaybeCaller, Extension(viewer): Extension<crate::viewers::ViewerIdentity>, Path(pid): Path<String>) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let p = load(&st, &pid).await?;
    access::deck_for(&st, &p.deck, caller.uuid(), Need::View).await?;
    let channel = channel(&st, &pid).await;
    let (p, rx) = {
        // Read again while nothing is told, so that no step falls between this reading and the first event.
        let mut told = channel.told.lock().await;
        let p = load(&st, &pid).await?;
        told.get_or_insert((p.updated_at, p.ended_at));
        (p, channel.tx.subscribe())
    };
    drop(channel);
    let ended = p.ended_at.is_some();
    let mut first = vec![LiveMsg { event: "state", data: pres_json(&st, &p).await }];
    if ended {
        first.push(LiveMsg { event: "ended", data: json!({ "id": pid }) });
    }
    let rest: std::pin::Pin<Box<dyn Stream<Item = LiveMsg> + Send>> =
        if ended { Box::pin(stream::empty()) } else { Box::pin(crate::routes::live::listen(rx)) };
    // The stream ends right after `ended`, including loss of access to its deck.
    let account = caller.uuid();
    let deck = p.deck.clone();
    let mut saw_initial_state = false;
    let stream = stream::iter(first)
        .chain(rest)
        .then(move |m| {
            let st = st.clone();
            let deck = deck.clone();
            let viewer = viewer.clone();
            let record = m.event == "state" && !saw_initial_state;
            if record { saw_initial_state = true; }
            async move {
                if crate::viewers::deck_for(&st, &deck, account, Need::View, &viewer).await.is_err()
                    || (record && crate::viewers::record(&st, &deck, account, &viewer).await.is_err()) {
                    LiveMsg { event: "ended", data: json!({ "role": null }) }
                } else { m }
            }
        })
        .scan(false, |done, m| {
            if *done {
                return futures::future::ready(None);
            }
            if m.event == "ended" {
                *done = true;
            }
            futures::future::ready(Some(m))
        })
        .map(|m| Ok::<_, Infallible>(Event::default().event(m.event).data(m.data.to_string())))
        .take_until(tokio::time::sleep(Duration::from_secs(300)));
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(60))))
}
