//! Whether somebody is signed in: asked once, and a sign-out still arrives.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use serde_json::json;

async fn connected(s: &Stack) {
    while s.accounts.listeners() == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn accounts_is_asked_once_for_many_edits_cursors_and_readers() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let id = s.deck(&ada, "Busy").await;
    connected(&s).await;
    let _live = LiveClient::connect(&s, &id, &ada).await;
    let before = s.accounts.questions();
    for n in 0..30 {
        assert_eq!(
            s.edits(&id, &ada, json!([{ "op": "add_slide", "slide": {} }]))
                .await
                .0,
            200
        );
        let body = json!({ "session": "tab", "cursor": { "x": n, "y": 0 } });
        assert_eq!(
            s.post(&format!("/v1/decks/{id}/presence"), &ada, body)
                .await
                .0,
            200
        );
        s.content(&id, &ada).await;
    }
    let asked = s.accounts.questions() - before;
    println!("{asked} questions to Accounts for 90 requests and a stream");
    // One when the feed opened after the first question, at most.
    assert!(asked <= 1, "{asked} questions");
    s.stop().await;
}

#[tokio::test]
async fn a_sign_out_ends_requests_and_the_open_stream() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    let id = s.deck(&ada, "Open").await;
    s.share("decks", &id, &ada, &bob.handle, "editor").await;
    connected(&s).await;
    let mut stream = s
        .http
        .get(format!("{}/v1/decks/{id}/live", s.url))
        .bearer_auth(&bob.token)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    s.accounts.sign_out(bob.uuid);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, body) = s.get(&format!("/v1/decks/{id}/content"), Some(&bob)).await;
    assert_eq!(
        (status, body["error"]["code"].as_str().unwrap()),
        (401, "token_inactive")
    );
    let ended = tokio::time::timeout(Duration::from_secs(14), async {
        while let Ok(Some(_)) = stream.chunk().await {}
    })
    .await;
    assert!(ended.is_ok(), "the open stream ends");
    assert_eq!(
        s.get(&format!("/v1/decks/{id}/content"), Some(&ada))
            .await
            .0,
        200
    );
    s.stop().await;
}

#[tokio::test]
async fn without_accounts_known_sign_ins_go_on_and_unknown_ones_get_503() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    s.deck(&ada, "Mine").await;
    connected(&s).await;
    assert_eq!(s.get("/v1/me", Some(&ada)).await.0, 200);
    s.accounts.down.store(true, Ordering::SeqCst);
    assert_eq!(s.get("/v1/me", Some(&ada)).await.0, 200);
    let (status, body) = s.get("/v1/me", Some(&bob)).await;
    assert_eq!(
        (status, body["error"]["code"].as_str().unwrap()),
        (503, "accounts_unreachable")
    );
    s.stop().await;
}

#[tokio::test]
async fn what_cannot_be_undone_always_asks_accounts() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    let gone = s.deck(&ada, "Gone").await;
    let kept = s.deck(&ada, "Kept").await;
    let (_, folder) = s.post("/v1/folders", &ada, json!({ "name": "Old" })).await;
    let folder = folder["id"].as_str().unwrap();
    let (status, offer) = s
        .post(
            &format!("/v1/decks/{kept}/transfer"),
            &ada,
            json!({ "to": bob.handle }),
        )
        .await;
    assert_eq!(status, 201, "{offer}");
    connected(&s).await;
    s.get("/v1/me", Some(&bob)).await;
    for path in [format!("/v1/decks/{gone}"), format!("/v1/folders/{folder}")] {
        assert_eq!(s.req("DELETE", &path, Some(&ada), None).await.0, 200);
    }
    // Both signed out, and the news hasn't arrived yet.
    s.accounts.sign_out_silently(ada.uuid);
    s.accounts.sign_out_silently(bob.uuid);
    let accept = format!("/v1/transfers/{}/accept", offer["id"].as_str().unwrap());
    let (status, r) = s.post(&accept, &bob, json!({})).await;
    assert_eq!(status, 401, "{r}");
    for (n, path) in [
        format!("/v1/folders/{folder}?permanent=true&confirm=Old"),
        format!("/v1/decks/{gone}?permanent=true&confirm=Gone"),
    ]
    .into_iter()
    .enumerate()
    {
        // The first refusal is remembered for every later request, so only the first path proves the question.
        let before = s.accounts.questions();
        assert_eq!(
            s.req("DELETE", &path, Some(&ada), None).await.0,
            401,
            "{path}"
        );
        assert!(n > 0 || s.accounts.questions() > before, "{path}");
    }
    let still: i64 =
        sqlx::query_scalar("select count(*) from decks where id = any($1) and owner = $2")
            .bind(vec![&gone, &kept])
            .bind(ada.uuid)
            .fetch_one(&s.pool)
            .await
            .unwrap();
    assert_eq!(still, 2);
    s.stop().await;
}
