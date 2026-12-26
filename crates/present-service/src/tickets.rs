//! Browser tickets: how a page of Present's own site reaches this service directly without holding a sign-in token.
//!
//! The site's server keeps the account's access token. When a page needs a live stream or an upload, that server asks
//! `POST /v1/tickets` for a ticket, with the token, and gives the page only the ticket. A ticket opens one named request,
//! once, within a minute. The ticket for a deck's stream comes with a second one for the page's own edits and presence in
//! that deck, which lasts as long as a stream can.
//!
//! Tickets work only from the site's exact origin. This service keeps the token behind a ticket and puts it on the
//! request itself, so every check that a token goes through (Accounts, access, organizations, viewer emails) runs as
//! usual.
//!
//! A ticket may come back to another copy of the service than the one that gave it, so tickets are in Postgres. The token
//! is encrypted there with a key made from the ticket's own secret, which only the page has: the table keeps just a hash
//! of it. Whoever reads the database can neither use a ticket nor see a token.

use std::time::Duration;

use aws_lc_rs::{aead, hkdf};
use axum::extract::{Request, State};
use axum::http::uri::PathAndQuery;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use silicon_accounts_client::Secret;
use uuid::Uuid;

use crate::access::{self, Need};
use crate::auth::MaybeCaller;
use crate::error::{ApiError, ApiResult};
use crate::extract::JsonBody;
use crate::state::AppState;
use crate::viewers::{self, ViewerIdentity};

/// The header a page sends a ticket in. An EventSource can't set headers, so a stream takes it as `?ticket=`.
pub const HEADER: &str = "x-present-ticket";
const EMAIL_HEADER: &str = "x-present-viewer-email";
/// How long a ticket waits to be used.
const LIFE: Duration = Duration::from_secs(60);
/// Edits and presence: a stream's five minutes, plus the minute its own ticket may wait.
const WRITES_LIFE: Duration = Duration::from_secs(360);
/// Unused tickets kept per account, and for everyone reading without one. Past that the oldest goes.
const MOST_PER_ACCOUNT: i64 = 200;
const MOST_ANONYMOUS: i64 = 5_000;

enum Opens {
    /// This request, once.
    One { method: Method, path: String },
    /// Edits and presence in this deck.
    Writes { deck: String },
}

/// Whom a ticket stands for.
struct Holder {
    token: Option<Secret>,
    /// The address an anonymous viewer entered on the site.
    email: Option<String>,
}

/// A holder on the way into and out of encryption.
#[derive(Serialize, Deserialize)]
struct Sealed {
    token: Option<String>,
    email: Option<String>,
}

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// The key that opens one ticket. Its secret is 32 random bytes, and nothing else is ever encrypted with it.
fn key(secret: &str) -> aead::LessSafeKey {
    let from = hkdf::Salt::new(hkdf::HKDF_SHA256, b"silicon-present browser ticket").extract(secret.as_bytes());
    let made = from.expand(&[b"sealed sign-in"], &aead::AES_256_GCM).expect("one key is never too long");
    aead::LessSafeKey::new(aead::UnboundKey::from(made))
}

/// What a ticket opens is sealed in too: a row whose request was changed no longer opens.
fn named(opens: &Opens) -> aead::Aad<Vec<u8>> {
    aead::Aad::from(match opens {
        Opens::One { method, path } => format!("one\n{method}\n{path}"),
        Opens::Writes { deck } => format!("writes\n{deck}"),
    }.into_bytes())
}

fn seal(secret: &str, opens: &Opens, holder: &Holder) -> ApiResult<Vec<u8>> {
    let failed = |_| ApiError::internal("a ticket could not be encrypted");
    let plain = Sealed { token: holder.token.as_ref().map(|t| t.expose().to_string()), email: holder.email.clone() };
    let mut data = serde_json::to_vec(&plain).map_err(ApiError::internal)?;
    let nonce: [u8; aead::NONCE_LEN] = rand::random();
    key(secret).seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), named(opens), &mut data).map_err(failed)?;
    Ok([nonce.as_slice(), &data].concat())
}

fn unseal(secret: &str, opens: &Opens, sealed: &[u8]) -> Option<Holder> {
    let (nonce, data) = sealed.split_at_checked(aead::NONCE_LEN)?;
    let mut data = data.to_vec();
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).ok()?;
    let plain = key(secret).open_in_place(nonce, named(opens), &mut data).ok()?;
    let plain: Sealed = serde_json::from_slice(plain).ok()?;
    Some(Holder { token: plain.token.map(Secret::new), email: plain.email })
}

/// Hands out a ticket.
async fn add(st: &AppState, account: Option<Uuid>, opens: &Opens, holder: &Holder, life: Duration) -> ApiResult<String> {
    let secret = hex::encode(rand::random::<[u8; 32]>());
    let (method, path, deck) = match opens {
        Opens::One { method, path } => (Some(method.as_str()), Some(path.as_str()), None),
        Opens::Writes { deck } => (None, None, Some(deck.as_str())),
    };
    sqlx::query("insert into browser_tickets (hash, account, method, path, deck, sealed, ends_at)
        values ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7))")
        .bind(hash(&secret)).bind(account).bind(method).bind(path).bind(deck).bind(seal(&secret, opens, holder)?).bind(life.as_secs_f64())
        .execute(&st.pool).await?;
    // Two queries, because `account = null` finds nothing and `is not distinct from` uses no index.
    match account {
        Some(account) => sqlx::query("delete from browser_tickets where hash in
            (select hash from browser_tickets where account = $1 order by ends_at desc offset $2)").bind(account).bind(MOST_PER_ACCOUNT),
        None => sqlx::query("delete from browser_tickets where hash in
            (select hash from browser_tickets where account is null order by ends_at desc offset $1)").bind(MOST_ANONYMOUS),
    }.execute(&st.pool).await?;
    Ok(secret)
}

#[derive(sqlx::FromRow)]
struct Row {
    method: Option<String>,
    path: Option<String>,
    deck: Option<String>,
    sealed: Vec<u8>,
    alive: bool,
}

fn fits(opens: &Opens, method: &Method, path: &str) -> bool {
    match opens {
        Opens::One { method: m, path: p } => m == method && p == path,
        Opens::Writes { deck } => method == Method::POST
            && matches!(path.split('/').collect::<Vec<_>>().as_slice(), ["", "v1", "decks", id, "updates" | "presence"] if id == deck),
    }
}

/// The holder of a ticket that opens this request. A ticket for one request is used up by any try.
async fn take(st: &AppState, secret: &str, method: &Method, path: &str) -> ApiResult<Holder> {
    let ended = || ApiError::unauthorized("ticket_invalid", "This ticket has ended or was already used.", "Ask the site for a new one.");
    const FOUND: &str = "method, path, deck, sealed, ends_at > now() as alive";
    // Edits and presence come many times a second, so their ticket is only read. Of several requests with the same ticket
    // for one request, on whichever copies, Postgres lets exactly one delete it.
    let writes: Option<Row> = sqlx::query_as(sql!("select {FOUND} from browser_tickets where hash = $1 and deck is not null"))
        .bind(hash(secret)).fetch_optional(&st.pool).await?;
    let row = match writes {
        Some(row) => row,
        None => sqlx::query_as(sql!("delete from browser_tickets where hash = $1 returning {FOUND}"))
            .bind(hash(secret)).fetch_optional(&st.pool).await?.ok_or_else(ended)?,
    };
    if !row.alive { return Err(ended()); }
    let opens = match (row.method, row.path, row.deck) {
        (Some(m), Some(path), None) => Opens::One { method: m.parse().map_err(|_| ended())?, path },
        (None, None, Some(deck)) => Opens::Writes { deck },
        _ => return Err(ended()),
    };
    if !fits(&opens, method, path) {
        return Err(ApiError::forbidden("ticket_wrong_request", "This ticket is for a different request.", "Ask the site for a ticket to this one."));
    }
    unseal(secret, &opens, &row.sealed).ok_or_else(ended)
}

#[derive(Deserialize)]
pub struct IssueBody {
    method: String,
    path: String,
}

/// `POST /v1/tickets {"method":"GET","path":"/v1/decks/{id}/live"}`: a ticket to that request, for whoever asks. Someone
/// who is neither signed in nor entered an email has nothing to carry: `ticket` is null, and the request works without.
pub async fn issue(State(st): State<AppState>, caller: MaybeCaller, Extension(viewer): Extension<ViewerIdentity>, JsonBody(body): JsonBody<IssueBody>) -> ApiResult<Response> {
    let account = caller.uuid();
    let signed_in = || account.ok_or_else(ApiError::sign_in_required);
    let mut writes = None;
    let method = match (body.method.as_str(), body.path.split('/').collect::<Vec<_>>().as_slice()) {
        ("GET", ["", "v1", "decks", id, "live"]) => {
            viewers::deck_for(&st, id, account, Need::View, &viewer).await?;
            if account.is_some() { writes = Some((*id).to_string()); }
            Method::GET
        }
        ("GET", ["", "v1", "presentations", id, "live"]) => {
            let deck = crate::routes::presentations::deck_of(&st, id).await?;
            viewers::deck_for(&st, &deck, account, Need::View, &viewer).await?;
            Method::GET
        }
        ("GET", ["", "v1", "library", "events"]) => { signed_in()?; Method::GET }
        ("POST", ["", "v1", "imports"]) => { signed_in()?; Method::POST }
        ("POST", ["", "v1", "decks", id, "imports" | "assets"]) => {
            access::deck_for(&st, id, Some(signed_in()?), Need::Edit).await?;
            Method::POST
        }
        _ => {
            return Err(ApiError::bad_request("ticket_not_offered", "Tickets are only for live streams and uploads.",
                "Send any other request through the site, or with `Authorization: Bearer <access token for present>`."));
        }
    };
    let token = caller.0.map(|c| c.token);
    let email = (viewer.source == Some("entered")).then_some(viewer.email).flatten();
    let holder = Holder { token, email };
    let one = if account.is_some() || holder.email.is_some() {
        Some(add(&st, account, &Opens::One { method, path: body.path }, &holder, LIFE).await?)
    } else { None };
    let writes = match writes {
        Some(deck) => Some(json!({ "ticket": add(&st, account, &Opens::Writes { deck }, &holder, WRITES_LIFE).await?, "expiresIn": WRITES_LIFE.as_secs() })),
        None => None,
    };
    let answer = Json(json!({ "ticket": one, "expiresIn": LIFE.as_secs(), "writes": writes }));
    Ok((StatusCode::CREATED, [(header::CACHE_CONTROL, "private, no-store")], answer).into_response())
}

fn take_header(headers: &mut HeaderMap) -> Option<String> {
    headers.remove(HEADER).map(|v| v.to_str().unwrap_or_default().trim().to_string())
}

/// `uri` without its `ticket`, and the ticket.
fn take_query(uri: &Uri) -> Option<(Uri, String)> {
    let query = uri.query()?;
    let secret = query.split('&').find_map(|pair| pair.strip_prefix("ticket="))?.to_string();
    let rest = query.split('&').filter(|pair| !pair.starts_with("ticket=")).collect::<Vec<_>>().join("&");
    let path = if rest.is_empty() { uri.path().to_string() } else { format!("{}?{rest}", uri.path()) };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(PathAndQuery::try_from(path).ok()?);
    Some((Uri::from_parts(parts).ok()?, secret))
}

/// Turns a request that carries a ticket into the one its holder could have sent with a token. Requests without one pass.
pub async fn redeem(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let secret = match take_header(req.headers_mut()) {
        Some(secret) => secret,
        None if req.method() == Method::GET => match take_query(req.uri()) {
            Some((uri, secret)) => { *req.uri_mut() = uri; secret }
            None => return next.run(req).await,
        },
        None => return next.run(req).await,
    };
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if origin.is_empty() || origin != st.cfg.site_origin() {
        return ApiError::forbidden("ticket_wrong_site", "Tickets work only on Silicon Present's own site.", "Open Silicon Present and try again there.").into_response();
    }
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let Holder { token, email } = match take(&st, &secret, &method, &path).await {
        Ok(found) => found,
        Err(error) => return error.into_response(),
    };
    let headers = req.headers_mut();
    headers.remove(header::AUTHORIZATION);
    headers.remove(EMAIL_HEADER);
    if let Some(token) = token && let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {}", token.expose())) {
        value.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, value);
    }
    if let Some(value) = email.and_then(|e| HeaderValue::from_str(&e).ok()) { headers.insert(EMAIL_HEADER, value); }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_leaves_the_address_as_the_handler_expects_it() {
        let (uri, secret) = take_query(&"/v1/decks/d1/live?ticket=abc&sv=AAE%3D&session=s".parse().unwrap()).unwrap();
        assert_eq!((uri.to_string().as_str(), secret.as_str()), ("/v1/decks/d1/live?sv=AAE%3D&session=s", "abc"));
        let (uri, _) = take_query(&"/v1/library/events?ticket=abc".parse().unwrap()).unwrap();
        assert_eq!(uri.to_string(), "/v1/library/events");
        assert!(take_query(&"/v1/search?q=ticket".parse().unwrap()).is_none());
    }

    #[test]
    fn a_ticket_opens_what_it_names_and_only_with_its_secret() {
        let one = Opens::One { method: Method::GET, path: "/v1/decks/d1/live".into() };
        assert!(fits(&one, &Method::GET, "/v1/decks/d1/live"));
        assert!(!fits(&one, &Method::GET, "/v1/decks/d2/live"));
        let writes = Opens::Writes { deck: "d1".into() };
        for path in ["/v1/decks/d1/updates", "/v1/decks/d1/presence"] {
            assert!(fits(&writes, &Method::POST, path), "{path}");
            assert!(!fits(&writes, &Method::GET, path), "{path}");
        }
        for path in ["/v1/decks/d2/updates", "/v1/decks/d1/edits", "/v1/decks/d1", "/v1/decks/d1/updates/x"] {
            assert!(!fits(&writes, &Method::POST, path), "{path}");
        }

        let holder = Holder { token: Some(Secret::new("the-sign-in".to_string())), email: Some("guest@example.com".into()) };
        let sealed = seal("secret", &one, &holder).unwrap();
        assert!(!sealed.windows(11).any(|w| w == b"the-sign-in") && !sealed.windows(5).any(|w| w == b"guest"));
        let opened = unseal("secret", &one, &sealed).unwrap();
        assert_eq!((opened.token.unwrap().expose(), opened.email.as_deref()), ("the-sign-in", Some("guest@example.com")));
        assert!(unseal("another", &one, &sealed).is_none());
        assert!(unseal("secret", &writes, &sealed).is_none(), "not for another request");
        assert!(unseal("secret", &one, &sealed[..8]).is_none());
        assert_ne!(sealed, seal("secret", &one, &holder).unwrap());
    }
}
