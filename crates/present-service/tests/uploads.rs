//! Uploads pass through in pieces: same answers, limits and checks as before, and nothing left behind when one is
//! repeated, refused or broken off.
mod common;

use common::{Person, Stack};
use reqwest::header::HeaderMap;
use serde_json::Value;
use sha2::{Digest, Sha256};

async fn put(s: &Stack, who: &Person, deck: &str, key: Option<&str>, body: impl Into<reqwest::Body>) -> (u16, Value, HeaderMap) {
    let mut r = s.http.post(format!("{}/v1/decks/{deck}/assets", s.url)).bearer_auth(&who.token).header("content-type", "image/png").header("x-filename", "Q4%20%F0%9F%93%8A.png");
    if let Some(key) = key { r = r.header("idempotency-key", key); }
    let r = r.body(body).send().await.unwrap();
    let (status, headers) = (r.status().as_u16(), r.headers().clone());
    let text = r.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)), headers)
}

/// How many files the storage holds, also half-written ones. Leftovers are removed in the background.
async fn kept(s: &Stack, expected: usize) {
    let dir = s.state.cfg.data_dir.clone().unwrap().join("assets");
    let count = || std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    for _ in 0..100 {
        if count() == expected { return; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(count(), expected);
}

async fn rows(s: &Stack) -> i64 {
    sqlx::query_scalar("select count(*) from assets").fetch_one(&s.pool).await.unwrap()
}

#[tokio::test]
async fn a_large_file_comes_back_as_it_was() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let deck = s.deck(&ada, "Files").await;
    // Larger than two parts, and not a multiple of one.
    let bytes: Vec<u8> = (0..20_000_123u32).map(|n| (n % 251) as u8).collect();
    let (status, asset, _) = put(&s, &ada, &deck, None, bytes.clone()).await;
    assert_eq!((status, asset["size"].as_u64(), asset["filename"].as_str()), (201, Some(20_000_123), Some("Q4 📊.png")), "{asset}");
    let id = asset["id"].as_str().unwrap();
    let (size, sha): (i64, String) = sqlx::query_as("select size, sha256 from assets where id = $1").bind(id).fetch_one(&s.pool).await.unwrap();
    assert_eq!((size, sha), (20_000_123, hex::encode(Sha256::digest(&bytes))));
    let r = s.http.get(format!("{}/v1/assets/{id}", s.url)).bearer_auth(&ada.token).send().await.unwrap();
    let h = r.headers().clone();
    assert_eq!((h["content-length"].to_str().unwrap(), h["content-type"].to_str().unwrap()), ("20000123", "image/png"));
    assert_eq!(h["content-disposition"].to_str().unwrap(), "inline; filename*=UTF-8''Q4%20%F0%9F%93%8A.png");
    assert_eq!((h["cache-control"].to_str().unwrap(), h["x-content-type-options"].to_str().unwrap()), ("private, no-store", "nosniff"));
    assert!(h["content-security-policy"].to_str().unwrap().starts_with("sandbox;"));
    assert!(r.bytes().await.unwrap() == bytes);
    // Not for someone without access, and a file that is gone says so.
    let bo = s.person("c:bo");
    assert_eq!(s.get(&format!("/v1/assets/{id}"), Some(&bo)).await.0, 403);
    std::fs::remove_file(s.state.cfg.data_dir.clone().unwrap().join("assets").join(id)).unwrap();
    let (status, gone) = s.get(&format!("/v1/assets/{id}"), Some(&ada)).await;
    assert_eq!((status, gone["error"]["code"].as_str()), (404, Some("asset_missing")));
}

#[tokio::test]
async fn a_repeated_upload_is_stored_once() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let deck = s.deck(&ada, "Files").await;
    let (status, first, h) = put(&s, &ada, &deck, Some("up-1"), "picture").await;
    assert_eq!((status, h.get("idempotent-replayed")), (201, None), "{first}");
    let (status, again, h) = put(&s, &ada, &deck, Some("up-1"), "picture").await;
    assert_eq!((status, again, h["idempotent-replayed"].to_str().unwrap()), (201, first, "true"));
    kept(&s, 1).await;
    // The same key never runs for another file, and never twice at the same time.
    let (status, other, _) = put(&s, &ada, &deck, Some("up-1"), "another picture").await;
    assert_eq!((status, other["error"]["code"].as_str()), (409, Some("idempotency_key_reused")));
    let (a, b) = tokio::join!(put(&s, &ada, &deck, Some("up-2"), "twice"), put(&s, &ada, &deck, Some("up-2"), "twice"));
    assert!(matches!((a.0, b.0), (201, 201 | 503) | (503, 201)), "{a:?} {b:?}");
    kept(&s, 2).await;
    assert_eq!(rows(&s).await, 2);
}

#[tokio::test]
async fn refused_uploads_leave_nothing_behind() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bo = s.person("c:bo");
    let deck = s.deck(&ada, "Files").await;
    s.share("decks", &deck, &ada, "c:bo", "viewer").await;
    for key in [None, Some("k")] {
        let (status, e, _) = put(&s, &ada, &deck, key, "").await;
        assert_eq!((status, e["error"]["code"].as_str()), (400, Some("empty_upload")));
        let (status, _, _) = put(&s, &bo, &deck, key, "not allowed").await;
        assert_eq!(status, 403);
        // The browser goes away in the middle.
        let half = futures::stream::iter([Ok(bytes::Bytes::from_static(b"half")), Err(std::io::Error::other("gone"))]);
        let mut r = s.http.post(format!("{}/v1/decks/{deck}/assets", s.url)).bearer_auth(&ada.token);
        if let Some(key) = key { r = r.header("idempotency-key", key); }
        assert!(r.body(reqwest::Body::wrap_stream(half)).send().await.is_err());
        kept(&s, 0).await;
        assert_eq!(rows(&s).await, 0);
    }
    // None of these used up the key.
    assert_eq!(put(&s, &ada, &deck, Some("k"), "now").await.0, 201);
    assert_eq!(put(&s, &bo, &deck, Some("k"), "still not allowed").await.0, 403);
    kept(&s, 1).await;
}
