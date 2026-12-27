//! Whether this copy runs and whether it can work. `/health` is a lightweight, unauthenticated
//! process snapshot. `/healthz` asks nobody else. `/readyz` asks only Postgres, so a slow
//! neighbour never takes every copy out at once.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Json;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, StatusCode, Version, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::MIGRATOR;
use crate::state::AppState;

/// In-process request counters used by the unauthenticated health snapshot.
pub struct HealthMetrics {
    started: std::time::Instant,
    requests_total: AtomicU64,
    requests_by_endpoint: Mutex<HashMap<String, u64>>,
}

impl HealthMetrics {
    pub fn new() -> Self {
        Self {
            started: std::time::Instant::now(),
            requests_total: AtomicU64::new(0),
            requests_by_endpoint: Mutex::new(HashMap::new()),
        }
    }

    pub fn record(&self, endpoint: &str) {
        self.requests_total.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut counts) = self.requests_by_endpoint.lock() {
            *counts.entry(endpoint.to_owned()).or_default() += 1;
        }
    }

    fn resource_bytes() -> (Option<u64>, Option<u64>, Option<u64>, Option<u64>) {
        let (memory_used, memory_total) = (
            read_proc_kb("VmRSS"),
            read_proc_kb_from("/proc/meminfo", "MemTotal"),
        );
        let storage = std::process::Command::new("df")
            .args(["-Pk", "."])
            .output()
            .ok();
        let (storage_used, storage_total) = storage
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|text| text.lines().last().map(str::to_owned))
            .and_then(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                Some((
                    fields.get(2)?.parse::<u64>().ok()? * 1024,
                    fields.get(1)?.parse::<u64>().ok()? * 1024,
                ))
            })
            .map(|(used, total)| (Some(used), Some(total)))
            .unwrap_or((None, None));
        (memory_used, memory_total, storage_used, storage_total)
    }

    pub fn snapshot(&self) -> Value {
        let (memory_used, memory_total, storage_used, storage_total) = Self::resource_bytes();
        let requests_by_endpoint = self
            .requests_by_endpoint
            .lock()
            .map(|counts| counts.clone())
            .unwrap_or_default();
        json!({
            "status": "ok",
            "service": "silicon-present",
            "uptime_seconds": self.started.elapsed().as_secs(),
            "memory": { "used_bytes": memory_used.map(|value| value * 1024), "total_bytes": memory_total.map(|value| value * 1024) },
            "storage": { "used_bytes": storage_used, "total_bytes": storage_total },
            "requests_total": self.requests_total.load(Ordering::Relaxed),
            "requests_by_endpoint": requests_by_endpoint,
            "process": { "pid": std::process::id() },
        })
    }
}

impl Default for HealthMetrics {
    fn default() -> Self {
        Self::new()
    }
}

fn read_proc_kb(key: &str) -> Option<u64> {
    read_proc_kb_from("/proc/self/status", key)
}

fn read_proc_kb_from(path: &str, key: &str) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name == key)
                .then(|| value.split_whitespace().next()?.parse::<u64>().ok())
                .flatten()
        })
}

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

pub async fn health(State(st): State<AppState>) -> Json<Value> {
    Json(st.health.snapshot())
}

pub async fn count_requests(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let raw_path = req.uri().path().to_owned();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|route| route.as_str().to_owned())
        .unwrap_or_else(|| "<unmatched>".to_owned());
    let response = next.run(req).await;
    if !matches!(
        raw_path.as_str(),
        "/health" | "/healthz" | "/readyz" | "/health/live" | "/health/ready"
    ) {
        st.health.record(&path);
    }
    response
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

#[cfg(test)]
mod tests {
    use super::HealthMetrics;

    #[test]
    fn snapshot_contains_request_metrics() {
        let metrics = HealthMetrics::new();
        metrics.record("/decks");
        let snapshot = metrics.snapshot();
        assert_eq!(snapshot["status"], "ok");
        assert_eq!(snapshot["requests_total"], 1);
        assert_eq!(snapshot["requests_by_endpoint"]["/decks"], 1);
    }
}
