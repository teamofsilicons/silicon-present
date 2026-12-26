//! Browser tickets: a page reaches this service directly for live streams and uploads, with no access token of its own.
//! A ticket opens only what it names, once, from the site's exact origin, and every access check still runs.
mod common;

use common::*;
use serde_json::{Value, json};

const SITE: &str = "http://web.test";

async fn ticket(s: &Stack, who: Option<&Person>, method: &str, path: &str) -> (u16, Value) {
    s.req("POST", "/v1/tickets", who, Some(json!({ "method": method, "path": path }))).await
}

/// A request as a page would send it: an origin and a ticket, never a token.
async fn page(s: &Stack, method: &str, path: &str, origin: Option<&str>, ticket: &str, body: Option<Value>) -> (u16, Value) {
    let mut headers = vec![("x-present-ticket", ticket)];
    if let Some(origin) = origin { headers.push(("origin", origin)); }
    s.req_h(method, path, None, body, &headers).await.0
}

/// Opens a stream as EventSource does, with the ticket in the address.
async fn stream(s: &Stack, path: &str, ticket: &str) -> reqwest::Response {
    let join = if path.contains('?') { '&' } else { '?' };
    s.http.get(format!("{}{path}{join}ticket={ticket}", s.url)).header("origin", SITE).send().await.unwrap()
}

#[tokio::test]
async fn a_page_follows_and_edits_a_deck_without_a_token() {
    let s = Stack::start().await;
    let (ada, bo) = (s.person("c:ada"), s.person("c:bo"));
    let id = s.deck(&ada, "Direct").await;
    s.share("decks", &id, &ada, "c:bo", "editor").await;
    let live = format!("/v1/decks/{id}/live");

    let (status, given) = ticket(&s, Some(&bo), "GET", &live).await;
    assert_eq!(status, 201, "{given}");
    let (one, writes) = (given["ticket"].as_str().unwrap(), given["writes"]["ticket"].as_str().unwrap());
    assert!(!given.to_string().contains(&bo.token), "the token never comes back");
    let opened = stream(&s, &format!("{live}?session=page-1"), one).await;
    assert_eq!(opened.status(), 200);
    assert_eq!(opened.headers()["access-control-allow-origin"], "*");
    assert!(opened.headers().get("access-control-allow-credentials").is_none(), "cookies are never accepted");
    let again = stream(&s, &live, one).await;
    assert_eq!(again.status(), 401, "a ticket is used once");
    assert_eq!(again.json::<Value>().await.unwrap()["error"]["code"], "ticket_invalid");

    // Edits and presence go up with the second ticket, as bo.
    let mut watching = LiveClient::connect(&s, &id, &ada).await;
    let doc = LiveClient::connect(&s, &id, &bo).await;
    let ops = json!([{ "op": "add_slide", "slide": { "id": "s_direct", "notes": "Straight to the backend" } }]);
    let (update, _) = present_deck::apply_ops_update(&doc.doc, &present_deck::parse_ops(&ops).unwrap()).unwrap();
    let sent = page(&s, "POST", &format!("/v1/decks/{id}/updates"), Some(SITE), writes, Some(json!({ "update": b64(&update), "session": "page-1" }))).await;
    assert_eq!(sent.0, 200, "{}", sent.1);
    assert_eq!(watching.receive().await.data["author"]["id"], "c:bo");
    let present = page(&s, "POST", &format!("/v1/decks/{id}/presence"), Some(SITE), writes, Some(json!({ "session": "page-1", "slide": null, "selection": [], "cursor": null }))).await;
    assert!(present.0 < 300, "{present:?}");

    // Only from the site, only in this deck, only edits and presence.
    let body = || Some(json!({ "update": b64(&update), "session": "page-1" }));
    for origin in [None, Some("https://evil.example"), Some("null"), Some("http://web.test.evil.example")] {
        let refused = page(&s, "POST", &format!("/v1/decks/{id}/updates"), origin, writes, body()).await;
        assert_eq!((refused.0, refused.1["error"]["code"].as_str().unwrap()), (403, "ticket_wrong_site"), "{origin:?}");
    }
    let other = s.deck(&bo, "Another").await;
    for (method, path) in [("POST", format!("/v1/decks/{other}/updates")), ("PATCH", format!("/v1/decks/{id}")), ("GET", format!("/v1/decks/{id}")), ("POST", "/v1/tickets".into())] {
        let refused = page(&s, method, &path, Some(SITE), writes, Some(json!({}))).await;
        assert_eq!((refused.0, refused.1["error"]["code"].as_str().unwrap()), (403, "ticket_wrong_request"), "{method} {path}");
    }

    // Access is checked on every request: taking the role away stops the ticket too.
    s.share("decks", &id, &ada, "c:bo", "viewer").await;
    assert_eq!(page(&s, "POST", &format!("/v1/decks/{id}/updates"), Some(SITE), writes, body()).await.0, 403);
    s.stop().await;
}

#[tokio::test]
async fn tickets_are_only_for_streams_and_uploads_the_caller_may_use() {
    let s = Stack::start().await;
    let (ada, bo) = (s.person("c:ada"), s.person("c:bo"));
    let id = s.deck(&ada, "Private").await;
    let live = format!("/v1/decks/{id}/live");
    for (method, path) in [("GET", format!("/v1/decks/{id}")), ("POST", live.clone()), ("DELETE", format!("/v1/decks/{id}")), ("GET", format!("{live}/")), ("GET", "https://evil.example/v1".into())] {
        let (status, body) = ticket(&s, Some(&ada), method, &path).await;
        assert_eq!((status, body["error"]["code"].as_str().unwrap()), (400, "ticket_not_offered"), "{method} {path}");
    }
    // The same answer the request itself gives.
    for who in [None, Some(&bo)] {
        assert_eq!(ticket(&s, who, "GET", &live).await.0, s.get(&live, who).await.0);
    }
    assert_eq!(ticket(&s, None, "POST", "/v1/imports").await.0, 401);
    assert_eq!(ticket(&s, None, "GET", "/v1/library/events").await.0, 401);
    assert!(ticket(&s, Some(&bo), "POST", &format!("/v1/decks/{id}/assets")).await.0 >= 403);
    let revoked = s.person("c:revoked");
    assert_eq!(ticket(&s, Some(&revoked), "GET", "/v1/library/events").await.1["error"]["code"], "token_inactive");

    // An upload: preflighted by the browser, then the file with its ticket.
    let path = format!("/v1/decks/{id}/assets");
    let asked = s.http.request(reqwest::Method::OPTIONS, format!("{}{path}", s.url)).header("origin", SITE)
        .header("access-control-request-method", "POST").header("access-control-request-headers", "content-type,x-filename,x-present-ticket").send().await.unwrap();
    assert!(asked.status().is_success());
    assert!(asked.headers()["access-control-allow-headers"].to_str().unwrap().contains("x-present-ticket"));
    let (_, given) = ticket(&s, Some(&ada), "POST", &path).await;
    assert_eq!(given["writes"], Value::Null);
    let send = || s.http.post(format!("{}{path}", s.url)).header("origin", SITE).header("x-present-ticket", given["ticket"].as_str().unwrap()).header("content-type", "image/png").body(PNG).send();
    assert_eq!(send().await.unwrap().status(), 201);
    assert_eq!(send().await.unwrap().status(), 401);
    s.stop().await;
}

#[tokio::test]
async fn readers_of_a_public_deck_need_a_ticket_only_for_their_email() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let id = s.deck(&ada, "Public").await;
    let live = format!("/v1/decks/{id}/live");
    let public = async |required: bool| assert_eq!(s.req("PUT", &format!("/v1/decks/{id}/public"), Some(&ada), Some(json!({ "mode": "view", "requireEmail": required }))).await.0, 200);
    public(false).await;
    let (status, open) = ticket(&s, None, "GET", &live).await;
    assert_eq!((status, &open["ticket"], &open["writes"]), (201, &Value::Null, &Value::Null), "nothing to carry");
    assert_eq!(s.http.get(format!("{}{live}", s.url)).header("origin", SITE).send().await.unwrap().status(), 200);

    public(true).await;
    assert_eq!(ticket(&s, None, "GET", &live).await.1["error"]["code"], "email_required");
    let ((status, given), _) = s.req_h("POST", "/v1/tickets", None, Some(json!({ "method": "GET", "path": live })), &[("x-present-viewer-email", "guest@example.com")]).await;
    assert_eq!(status, 201, "{given}");
    assert_eq!(given["writes"], Value::Null, "an entered email is not a sign-in");
    assert_eq!(stream(&s, &live, given["ticket"].as_str().unwrap()).await.status(), 200);
    s.stop().await;
}

#[tokio::test]
async fn the_issuer_is_read_from_an_accounts_that_was_only_given_by_address() {
    use present_service::auth::{AccountsTokenVerifier, TokenVerifier};
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let client = silicon_accounts_client::AccountsClient::builder().base_url(s.state.cfg.accounts_backend_url.clone()).build().unwrap();
    let verifier = AccountsTokenVerifier::new(client.clone(), "present", None, "sa_app_test");
    assert_eq!(verifier.verify(&ada.token).await.unwrap().uuid, ada.uuid);
    let other = AccountsTokenVerifier::new(client, "present", Some("https://accounts.example.com"), "sa_app_test");
    assert!(other.verify(&ada.token).await.is_err(), "a token of another issuer is refused");
    s.stop().await;
}
