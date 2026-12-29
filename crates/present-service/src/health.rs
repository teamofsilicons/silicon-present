//! Whether this copy runs and whether it can work. `/healthz` asks nobody else. `/readyz` asks only Postgres, so a slow
//! neighbour never takes every copy out at once. `/health` (routes/search.rs) stays as it is for the current deployment.

use std::time::Duration;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, Version, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::MIGRATOR;
use crate::state::AppState;

/// `None` when the database answers and has every migration this version needs; otherwise a short name for the reason
/// and what to do. A database that is already newer is fine: during an update, old and new copies run side by side.
async fn database_problem(st: &AppState) -> Option<(&'static str, String)> {
    let needed: Vec<i64> = MIGRATOR.iter().map(|m| m.version).collect();
    let done = sqlx::query_scalar::<_, i64>(
        "select count(*) from _sqlx_migrations where success and version = any($1)",
    )
    .bind(&needed)
    .fetch_one(&st.pool);
    let missing = match tokio::time::timeout(Duration::from_secs(3), done).await {
        Ok(Ok(done)) => needed.len() as i64 - done,
        // There is no table of migrations yet.
        Ok(Err(sqlx::Error::Database(e))) if e.code().as_deref() == Some("42P01") => {
            needed.len() as i64
        }
        _ => return Some(("database_unreachable", "Postgres doesn't answer.".into())),
    };
    (missing > 0).then(|| {
        (
            "migrations_missing",
            format!(
                "The database lacks {missing} of {} migrations: run `present-service migrate`.",
                needed.len()
            ),
        )
    })
}

/// Waits until the database can be used. False when this copy is told to stop first.
pub async fn database_ready(st: &AppState) -> bool {
    let mut said = "";
    while !st.stopping.is_cancelled() {
        let Some((reason, text)) = database_problem(st).await else {
            return true;
        };
        if said != reason {
            tracing::warn!("not ready ({reason}): {text}");
            said = reason;
        }
        tokio::select! { () = st.stopping.cancelled() => {}, () = tokio::time::sleep(Duration::from_secs(2)) => {} }
    }
    false
}

pub async fn healthz() -> &'static str {
    "ok"
}

pub async fn readyz(State(st): State<AppState>) -> Response {
    let problem = if st.stopping.is_cancelled() {
        Some(("stopping", "This copy is stopping.".into()))
    } else {
        database_problem(&st).await
    };
    match problem {
        None => Json(json!({ "ready": true })).into_response(),
        Some((reason, message)) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ready": false, "reason": reason, "message": message })),
        )
            .into_response(),
    }
}

/// While this copy stops, every answer closes its connection, so the next request goes to another copy.
pub async fn close_when_stopping(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let one = req.version() <= Version::HTTP_11;
    let mut resp = next.run(req).await;
    if one && st.stopping.is_cancelled() {
        resp.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    resp
}
