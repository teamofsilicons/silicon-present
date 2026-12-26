//! Browser tickets: how a page of Present's own site reaches this service directly without holding a sign-in token.
//!
//! The site's server keeps the account's access token. When a page needs a live stream or an upload, that server asks
//! `POST /v1/tickets` for a ticket, with the token, and gives the page only the ticket. A ticket opens one named request,
//! once, within a minute. The ticket for a deck's stream comes with a second one for the page's own edits and presence in
//! that deck, which lasts as long as a stream can.
//!
//! Tickets work only from the site's exact origin. This service keeps the token behind a ticket in memory and puts it on
//! the request itself, so every check that a token goes through (Accounts, access, organizations, viewer emails) runs as
//! usual. One process serves Present (rooms are in memory too); a restart ends its tickets and pages ask for new ones.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::uri::PathAndQuery;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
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
const MOST_PER_ACCOUNT: usize = 200;
const MOST_ANONYMOUS: usize = 5_000;

enum Opens {
    /// This request, once.
    One { method: Method, path: String },
    /// Edits and presence in this deck.
    Writes { deck: String },
}

struct Ticket {
    opens: Opens,
    token: Option<Secret>,
    account: Option<Uuid>,
    /// The address an anonymous viewer entered on the site.
    email: Option<String>,
    ends: Instant,
}

/// The tickets handed out and not used up, by the hash of their secret.
#[derive(Default)]
pub struct Tickets(Mutex<HashMap<[u8; 32], Ticket>>);

fn hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

impl Tickets {
    fn add(&self, ticket: Ticket) -> String {
        let mut all = self.0.lock().expect("tickets lock");
        let now = Instant::now();
        all.retain(|_, t| t.ends > now);
        let mine: Vec<_> = all.iter().filter(|(_, t)| t.account == ticket.account).map(|(key, t)| (t.ends, *key)).collect();
        let most = if ticket.account.is_some() { MOST_PER_ACCOUNT } else { MOST_ANONYMOUS };
        if mine.len() >= most && let Some((_, oldest)) = mine.into_iter().min() {
            all.remove(&oldest);
        }
        let secret = hex::encode(rand::random::<[u8; 32]>());
        all.insert(hash(&secret), ticket);
        secret
    }

    /// The token and email behind a ticket that opens this request. A ticket for one request is used up by any try.
    fn redeem(&self, secret: &str, method: &Method, path: &str) -> ApiResult<(Option<Secret>, Option<String>)> {
        let ended = || ApiError::unauthorized("ticket_invalid", "This ticket has ended or was already used.", "Ask the site for a new one.");
        let key = hash(secret);
        let mut all = self.0.lock().expect("tickets lock");
        let ticket = all.get(&key).ok_or_else(ended)?;
        let alive = ticket.ends > Instant::now();
        let fits = match &ticket.opens {
            Opens::One { method: m, path: p } => m == method && p == path,
            Opens::Writes { deck } => method == Method::POST
                && matches!(path.split('/').collect::<Vec<_>>().as_slice(), ["", "v1", "decks", id, "updates" | "presence"] if id == deck),
        };
        let found = (ticket.token.clone(), ticket.email.clone());
        if !alive || matches!(ticket.opens, Opens::One { .. }) { all.remove(&key); }
        if !alive { return Err(ended()); }
        if !fits {
            return Err(ApiError::forbidden("ticket_wrong_request", "This ticket is for a different request.", "Ask the site for a ticket to this one."));
        }
        Ok(found)
    }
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
    let ticket = |opens, life| Ticket { opens, token: token.clone(), account, email: email.clone(), ends: Instant::now() + life };
    let one = (account.is_some() || email.is_some()).then(|| st.tickets.add(ticket(Opens::One { method, path: body.path }, LIFE)));
    let writes = writes.map(|deck| json!({ "ticket": st.tickets.add(ticket(Opens::Writes { deck }, WRITES_LIFE)), "expiresIn": WRITES_LIFE.as_secs() }));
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
    let (token, email) = match st.tickets.redeem(&secret, req.method(), req.uri().path()) {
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

    fn ticket(opens: Opens, account: Option<Uuid>, life: Duration) -> Ticket {
        Ticket { opens, token: None, account, email: None, ends: Instant::now() + life }
    }

    #[test]
    fn tickets_open_what_they_name_and_nothing_else() {
        let t = Tickets::default();
        let live = "/v1/decks/d1/live";
        let one = || t.add(ticket(Opens::One { method: Method::GET, path: live.into() }, None, LIFE));
        let secret = one();
        assert!(t.redeem(&secret, &Method::GET, live).is_ok());
        assert_eq!(t.redeem(&secret, &Method::GET, live).unwrap_err().code, "ticket_invalid", "once only");
        let secret = one();
        assert_eq!(t.redeem(&secret, &Method::GET, "/v1/decks/d2/live").unwrap_err().code, "ticket_wrong_request");
        assert_eq!(t.redeem(&secret, &Method::GET, live).unwrap_err().code, "ticket_invalid", "a wrong try uses it up");

        let writes = t.add(ticket(Opens::Writes { deck: "d1".into() }, Some(Uuid::new_v4()), LIFE));
        for path in ["/v1/decks/d1/updates", "/v1/decks/d1/presence", "/v1/decks/d1/updates"] {
            assert!(t.redeem(&writes, &Method::POST, path).is_ok(), "{path}");
        }
        for path in ["/v1/decks/d2/updates", "/v1/decks/d1/edits", "/v1/decks/d1", "/v1/decks/d1/updates/x"] {
            assert_eq!(t.redeem(&writes, &Method::POST, path).unwrap_err().code, "ticket_wrong_request", "{path}");
        }
        assert!(t.redeem(&writes, &Method::GET, "/v1/decks/d1/updates").is_err());

        let late = t.add(ticket(Opens::Writes { deck: "d1".into() }, None, Duration::ZERO));
        assert_eq!(t.redeem(&late, &Method::POST, "/v1/decks/d1/updates").unwrap_err().code, "ticket_invalid");
    }

    #[test]
    fn one_account_never_pushes_out_anothers_tickets() {
        let t = Tickets::default();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let writes = |account| ticket(Opens::Writes { deck: "d1".into() }, Some(account), LIFE);
        let theirs = t.add(writes(b));
        let first = t.add(writes(a));
        for _ in 0..MOST_PER_ACCOUNT { t.add(writes(a)); }
        assert!(t.redeem(&first, &Method::POST, "/v1/decks/d1/updates").is_err());
        assert!(t.redeem(&theirs, &Method::POST, "/v1/decks/d1/updates").is_ok());
        assert_eq!(t.0.lock().unwrap().len(), MOST_PER_ACCOUNT + 1);
    }
}
