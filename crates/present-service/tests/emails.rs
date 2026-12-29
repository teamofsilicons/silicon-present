//! The email worker: every copy runs it, an email goes out once, a dead copy's email is sent by another one, and
//! nothing from before the worker is ever sent.
mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use common::Stack;
use present_service::mail;
use present_service::{AppState, Deps};
use serde_json::{Value, json};

/// A stand-in for Postmark that records what it gets and answers with the statuses given, then with 200.
async fn postmark(statuses: Vec<u16>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, statuses) = (seen.clone(), Arc::new(Mutex::new(statuses)));
    let app = axum::Router::new().route(
        "/email",
        axum::routing::post(move |axum::Json(mail): axum::Json<Value>| {
            let (log, statuses) = (log.clone(), statuses.clone());
            async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                log.lock().unwrap().push(mail);
                let next = {
                    let mut s = statuses.lock().unwrap();
                    if s.is_empty() { 200 } else { s.remove(0) }
                };
                (StatusCode::from_u16(next).unwrap(), axum::Json(json!({})))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

/// One more copy of the service's state on the same database, with emails switched on and no workers of its own.
fn copy(s: &Stack, url: &str) -> AppState {
    let mut cfg = s.state.cfg.clone();
    cfg.postmark_token = Some("test".into());
    cfg.postmark_url = url.into();
    AppState::new(
        cfg,
        s.pool.clone(),
        Deps {
            verifier: s.state.verifier.clone(),
            directory: s.directory.clone(),
            ting: None,
            converter: None,
        },
    )
}

async fn row(s: &Stack, key: &str) -> (String, i32, Option<String>) {
    sqlx::query_as(
        "select state, attempts, last_error from email_outbox where idempotency_key = $1",
    )
    .bind(key)
    .fetch_one(&s.pool)
    .await
    .unwrap()
}

async fn due_now(s: &Stack, key: &str) {
    sqlx::query("update email_outbox set next_attempt_at = now() where idempotency_key = $1")
        .bind(key)
        .execute(&s.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn two_copies_send_each_email_once() {
    let s = Stack::start().await;
    let (url, seen) = postmark(vec![]).await;
    let (one, two) = (copy(&s, &url), copy(&s, &url));
    for n in 0..12 {
        mail::queue_email(
            &one,
            &format!("k{n}"),
            &format!("p{n}@example.test"),
            "Hello",
            "Text",
        )
        .await
        .unwrap();
        // A repeated request queues nothing more.
        mail::queue_email(
            &two,
            &format!("k{n}"),
            &format!("p{n}@example.test"),
            "Hello",
            "Text",
        )
        .await
        .unwrap();
    }
    let (a, b) = tokio::join!(mail::deliver_due(&one), mail::deliver_due(&two));
    assert_eq!(a.unwrap() + b.unwrap(), 12);
    let mut to: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|m| m["To"].as_str().unwrap().to_string())
        .collect();
    to.sort();
    to.dedup();
    assert_eq!((to.len(), seen.lock().unwrap().len()), (12, 12));
    assert_eq!(row(&s, "k0").await, ("sent".into(), 1, None));
}

#[tokio::test]
async fn emails_from_before_the_worker_are_never_sent() {
    let s = Stack::start().await;
    let (url, seen) = postmark(vec![]).await;
    // Exactly what older versions wrote: every state, and no time for a next attempt.
    for state in ["pending", "failed", "not_configured", "sent"] {
        sqlx::query("insert into email_outbox (idempotency_key, to_email, subject, body, state) values ($1, 'old@example.test', 'Old', 'Old', $1)")
            .bind(state).execute(&s.pool).await.unwrap();
    }
    let st = copy(&s, &url);
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 0);
    assert!(seen.lock().unwrap().is_empty());
    for state in ["pending", "failed", "not_configured", "sent"] {
        assert_eq!(row(&s, state).await, (state.into(), 0, None));
    }
    // Without a token an email is kept, and switching Postmark on later doesn't send it either.
    mail::queue_email(&s.state, "kept", "new@example.test", "Hello", "Text")
        .await
        .unwrap();
    assert_eq!(row(&s, "kept").await.0, "not_configured");
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 0);
}

#[tokio::test]
async fn failures_are_retried_when_that_can_help_and_a_dead_copy_loses_nothing() {
    let s = Stack::start().await;
    let (url, seen) = postmark(vec![500, 200, 422]).await;
    let st = copy(&s, &url);
    mail::queue_email(&st, "again", "a@example.test", "Hello", "Text")
        .await
        .unwrap();
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 0);
    let (state, attempts, error) = row(&s, "again").await;
    assert_eq!((state.as_str(), attempts), ("pending", 1));
    assert!(error.unwrap().contains("500"));
    assert_eq!(
        mail::deliver_due(&st).await.unwrap(),
        0,
        "not before its time"
    );
    due_now(&s, "again").await;
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 1);
    assert_eq!(row(&s, "again").await, ("sent".into(), 2, None));

    mail::queue_email(&st, "refused", "b@example.test", "Hello", "Text")
        .await
        .unwrap();
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 0);
    assert_eq!(
        row(&s, "refused").await.0,
        "failed",
        "an address Postmark refuses is not tried again"
    );

    // A copy took this one and died: its lease is over, so another copy sends it.
    mail::queue_email(&st, "orphan", "c@example.test", "Hello", "Text")
        .await
        .unwrap();
    sqlx::query("update email_outbox set attempts = 1, next_attempt_at = now() - interval '1 second' where idempotency_key = 'orphan'").execute(&s.pool).await.unwrap();
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 1);
    assert_eq!(seen.lock().unwrap().len(), 4);

    // A copy that is stopping takes nothing new.
    mail::queue_email(&st, "later", "d@example.test", "Hello", "Text")
        .await
        .unwrap();
    st.stopping.cancel();
    assert_eq!(mail::deliver_due(&st).await.unwrap(), 0);
    assert_eq!(row(&s, "later").await.0, "pending");
}

#[tokio::test]
async fn the_worker_sends_a_new_email_at_once_and_a_failed_one_when_it_is_due() {
    let s = Stack::start().await;
    let (url, seen) = postmark(vec![200, 500]).await;
    let st = copy(&s, &url);
    let worker = tokio::spawn(mail::run_worker(st.clone()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    for (key, wait) in [("first", 1), ("second", 13)] {
        mail::queue_email(&st, key, "a@example.test", "Hello", "Text")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(wait), async {
            while row(&s, key).await.0 != "sent" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect(key);
    }
    assert_eq!(seen.lock().unwrap().len(), 3);
    st.stopping.cancel();
    tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .expect("it stops at once")
        .unwrap();
}
