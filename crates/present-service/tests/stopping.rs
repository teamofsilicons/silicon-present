//! Health and stopping: what the pod's own checks see, and how a copy that is told to stop ends.
mod common;

use std::time::Duration;

use common::{Sse, Stack};
use present_service::{AppState, Deps};
use serde_json::{Value, json};

/// One more copy of the service, on this database or another one.
async fn copy(s: &Stack, pool: sqlx::PgPool, stop_wait: Duration) -> (String, AppState, tokio::task::JoinHandle<std::io::Result<()>>) {
    let mut cfg = s.state.cfg.clone();
    cfg.stop_wait = stop_wait;
    let st = AppState::new(cfg, pool, Deps { verifier: s.state.verifier.clone(), directory: s.directory.clone(), ting: None, converter: None });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(present_service::serve(listener, st.clone()));
    (url, st, server)
}

async fn get(url: &str) -> (u16, Value) {
    let r = reqwest::get(url).await.unwrap();
    let status = r.status().as_u16();
    let text = r.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

#[tokio::test]
async fn ready_only_with_a_database_that_has_every_migration() {
    let s = Stack::start().await;
    assert_eq!(get(&format!("{}/healthz", s.url)).await, (200, json!("ok")));
    assert_eq!(get(&format!("{}/readyz", s.url)).await, (200, json!({ "ready": true })));
    assert_eq!(get(&format!("{}/health", s.url)).await.1["ok"], true);
    // A database nobody migrated.
    let (url, st, _) = copy(&s, sqlx::PgPool::connect(&common::admin_url()).await.unwrap(), Duration::ZERO).await;
    let (status, body) = get(&format!("{url}/readyz")).await;
    assert_eq!((status, body["reason"].as_str()), (503, Some("migrations_missing")), "{body}");
    assert_eq!(get(&format!("{url}/healthz")).await.0, 200);
    st.stopping.cancel();
    assert!(!present_service::health::database_ready(&st).await);
    // One migration short.
    sqlx::query("update _sqlx_migrations set success = false where version = 8").execute(&s.pool).await.unwrap();
    let (status, body) = get(&format!("{}/readyz", s.url)).await;
    assert_eq!((status, body["message"].as_str().unwrap().contains("lacks 1 of")), (503, true), "{body}");
    // No database at all: the program still runs, so it isn't restarted for nothing.
    let nobody = sqlx::postgres::PgPoolOptions::new().acquire_timeout(Duration::from_secs(1)).connect_lazy("postgres://present@127.0.0.1:1/none").unwrap();
    let (url, _, _) = copy(&s, nobody, Duration::ZERO).await;
    assert_eq!(get(&format!("{url}/healthz")).await.0, 200);
    assert_eq!(get(&format!("{url}/readyz")).await.1["reason"], "database_unreachable");
}

#[tokio::test]
async fn a_stopping_copy_ends_every_stream_and_finishes_its_requests() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let deck = s.deck(&ada, "Public").await;
    assert_eq!(s.req("PUT", &format!("/v1/decks/{deck}/public"), Some(&ada), Some(json!({ "mode": "view" }))).await.0, 200);
    let (_, show) = s.post(&format!("/v1/decks/{deck}/presentations"), &ada, json!({})).await;
    let (url, st, server) = copy(&s, s.pool.clone(), Duration::from_secs(1)).await;
    let live = format!("{url}/v1/decks/{deck}/live");
    let follow = format!("{url}/v1/presentations/{}/live", show["id"].as_str().unwrap());
    let mut streams = Vec::new();
    for (address, token, first) in [(&live, Some(ada.token.as_str()), "sync"), (&live, None, "sync"), (&follow, Some(ada.token.as_str()), "state"), (&follow, None, "state")] {
        let mut stream = Sse::connect(address, token).await;
        stream.next(first).await;
        streams.push(stream);
    }
    st.stopping.cancel();
    for (n, mut stream) in streams.into_iter().enumerate() {
        tokio::time::timeout(Duration::from_millis(700), async { while stream.rx.recv().await.is_some() {} }).await.unwrap_or_else(|_| panic!("stream {n} did not end"));
    }
    // Until everyone has noticed, requests that still come here are answered, each on a connection of its own.
    let ready = reqwest::get(format!("{url}/readyz")).await.unwrap();
    assert_eq!((ready.status().as_u16(), ready.headers()["connection"].to_str().unwrap()), (503, "close"));
    assert_eq!(ready.json::<Value>().await.unwrap()["reason"], "stopping");
    assert_eq!(get(&format!("{url}/v1/decks/{deck}")).await.0, 200);
    tokio::time::timeout(Duration::from_secs(5), server).await.expect("the copy ends").unwrap().unwrap();
    assert!(reqwest::get(format!("{url}/healthz")).await.is_err());
    // The other copy carries on.
    assert_eq!(get(&format!("{}/readyz", s.url)).await.0, 200);
}
