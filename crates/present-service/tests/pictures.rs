//! Pictures of slides: used again while nothing changed, and only ever shown to somebody who may see the slide now.

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::*;
use serde_json::json;

async fn picture(s: &Stack, path: &str, who: Option<&Person>) -> (u16, Vec<u8>) {
    let mut req = s.http.get(format!("{}{path}", s.url));
    if let Some(p) = who {
        req = req.bearer_auth(&p.token);
    }
    let r = req.send().await.unwrap();
    (r.status().as_u16(), r.bytes().await.unwrap().to_vec())
}

#[tokio::test]
async fn an_unchanged_slide_is_drawn_once_and_a_changed_one_again() {
    let s = Stack::start().await;
    s.converter.lasting.store(true, Ordering::SeqCst);
    let ada = s.person("c:ada");
    let id = s.deck(&ada, "Pictures").await;
    let content = s.content(&id, &ada).await;
    let slide = first_slide(&content);
    let element = content["slides"][0]["elements"][0]["id"].as_str().unwrap();
    let path = format!("/v1/decks/{id}/slides/{slide}/render");
    let (status, first) = picture(&s, &path, Some(&ada)).await;
    assert_eq!(status, 200);
    let sent = s.converter.calls.lock().unwrap().last().cloned().unwrap().1;
    assert!(
        sent.get("at").is_none(),
        "the converter decides whether a slide needs time"
    );
    assert_eq!(picture(&s, &path, Some(&ada)).await, (200, first.clone()));
    assert_eq!(s.converter.renders(), 1);

    // Another slide changes nothing here. Another size or format is another picture.
    s.edits(
        &id,
        &ada,
        json!([{ "op": "add_slide", "slide": { "id": "s_other" } }]),
    )
    .await;
    assert_eq!(picture(&s, &path, Some(&ada)).await, (200, first.clone()));
    assert_eq!(s.converter.renders(), 1);
    picture(&s, &format!("{path}?width=640"), Some(&ada)).await;
    picture(&s, &format!("{path}?format=jpg"), Some(&ada)).await;
    assert_eq!(s.converter.renders(), 3);

    let (status, r) = s
        .edits(&id, &ada, json!([{ "op": "update_element", "slide": slide, "element": element, "set": { "text": "New" } }]))
        .await;
    assert_eq!(status, 200, "{r}");
    let (_, changed) = picture(&s, &path, Some(&ada)).await;
    assert_ne!(changed, first);
    assert_eq!(s.converter.renders(), 4);
    s.stop().await;
}

#[tokio::test]
async fn a_picture_that_can_change_by_itself_is_drawn_every_time() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let id = s.deck(&ada, "Live").await;
    let slide = first_slide(&s.content(&id, &ada).await);
    let path = format!("/v1/decks/{id}/slides/{slide}/render");
    let first = picture(&s, &path, Some(&ada)).await;
    assert_ne!(picture(&s, &path, Some(&ada)).await, first);
    assert_eq!(s.converter.renders(), 2);
    s.stop().await;
}

#[tokio::test]
async fn a_kept_picture_is_only_for_who_may_see_the_slide_now() {
    let s = Stack::start().await;
    s.converter.lasting.store(true, Ordering::SeqCst);
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    let eve = s.person("c:eve");
    let id = s.deck(&ada, "Shared for a while").await;
    let slide = first_slide(&s.content(&id, &ada).await);
    let path = format!("/v1/decks/{id}/slides/{slide}/render");
    s.share("decks", &id, &ada, &bob.handle, "viewer").await;
    assert_eq!(picture(&s, &path, Some(&bob)).await.0, 200);
    assert_eq!(picture(&s, &path, Some(&bob)).await.0, 200);
    assert_eq!(picture(&s, &path, Some(&eve)).await.0, 403);
    assert_eq!(picture(&s, &path, None).await.0, 401);

    let (status, r) = s
        .req(
            "DELETE",
            &format!("/v1/decks/{id}/access/{}", bob.uuid),
            Some(&ada),
            None,
        )
        .await;
    assert_eq!(status, 204, "{r}");
    let (status, body) = picture(&s, &path, Some(&bob)).await;
    assert_eq!(status, 403);
    assert!(!body.starts_with(&PNG[..4]));
    assert_eq!(picture(&s, &path, Some(&ada)).await.0, 200);
    assert_eq!(s.converter.renders(), 1, "all of this came from the store");

    // A public deck, until it is private again.
    let public = format!("/v1/decks/{id}/public");
    s.req("PUT", &public, Some(&ada), Some(json!({ "mode": "view" })))
        .await;
    assert_eq!(picture(&s, &path, None).await.0, 200);
    s.req("PUT", &public, Some(&ada), Some(json!({ "mode": "off" })))
        .await;
    assert_eq!(picture(&s, &path, None).await.0, 401);
    // An old version is for editors, also when its picture is there.
    s.share("decks", &id, &ada, &bob.handle, "viewer").await;
    s.edits(&id, &ada, json!([{ "op": "add_slide", "slide": {} }]))
        .await;
    let old = format!("{path}?version=1");
    assert_eq!(picture(&s, &old, Some(&ada)).await.0, 200);
    assert_eq!(picture(&s, &old, Some(&bob)).await.0, 403);
    s.stop().await;
}

#[tokio::test]
async fn who_loses_access_while_a_picture_is_drawn_does_not_get_it() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    let id = s.deck(&ada, "Slow").await;
    let slide = first_slide(&s.content(&id, &ada).await);
    s.share("decks", &id, &ada, &bob.handle, "viewer").await;
    let go = Arc::new(tokio::sync::Notify::new());
    *s.converter.slow.lock().unwrap() = Some(go.clone());
    let path = format!("/v1/decks/{id}/slides/{slide}/render");
    let ((status, _), ()) = tokio::join!(picture(&s, &path, Some(&bob)), async {
        while s.converter.renders() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        s.req(
            "DELETE",
            &format!("/v1/decks/{id}/access/{}", bob.uuid),
            Some(&ada),
            None,
        )
        .await;
        go.notify_one();
    });
    assert_eq!(status, 403);
    s.stop().await;
}
