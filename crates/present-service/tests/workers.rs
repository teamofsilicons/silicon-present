//! The workers of the two outboxes sleep while there is nothing to do, and miss nothing.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use uuid::Uuid;

async fn arrives(s: &Stack, within: Duration) -> Duration {
    let from = Instant::now();
    while s.ting.sent.lock().unwrap().is_empty() {
        assert!(
            from.elapsed() < within,
            "nothing was sent within {within:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    from.elapsed()
}

#[tokio::test]
async fn an_idle_copy_leaves_the_database_alone() {
    let s = Stack::start().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let from: time::OffsetDateTime = sqlx::query_scalar("select clock_timestamp()")
        .fetch_one(&s.pool)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    let since: Vec<String> = sqlx::query_scalar(
        "select query from pg_stat_activity where datname = current_database() and pid <> pg_backend_pid() and query_start > $1",
    )
    .bind(from)
    .fetch_all(&s.pool)
    .await
    .unwrap();
    assert_eq!(since, Vec::<String>::new());
    s.stop().await;
}

#[tokio::test]
async fn a_new_ting_goes_at_once_and_a_failed_one_when_it_is_due() {
    let s = Stack::start().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    present_service::tings::enqueue(
        &s.state,
        "present.commentCreated",
        Uuid::new_v4(),
        None,
        "one",
        json!({}),
    )
    .await
    .unwrap();
    assert!(arrives(&s, Duration::from_secs(1)).await < Duration::from_secs(1));

    s.ting.sent.lock().unwrap().clear();
    s.ting
        .fail_next
        .store(1, std::sync::atomic::Ordering::SeqCst);
    present_service::tings::enqueue(
        &s.state,
        "present.commentCreated",
        Uuid::new_v4(),
        None,
        "two",
        json!({}),
    )
    .await
    .unwrap();
    let took = arrives(&s, Duration::from_secs(6)).await;
    assert!(
        took >= Duration::from_secs(1),
        "it waited for its time: {took:?}"
    );
    s.stop().await;
}

#[tokio::test]
async fn a_ting_that_waits_when_a_copy_starts_is_sent() {
    let s = Stack::start().await;
    s.state.stopping.cancel();
    tokio::time::sleep(Duration::from_millis(200)).await;
    present_service::tings::enqueue(
        &s.state,
        "present.commentCreated",
        Uuid::new_v4(),
        None,
        "left",
        json!({}),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(s.ting.sent.lock().unwrap().is_empty());
    let other = s.another_copy().await;
    arrives(&s, Duration::from_secs(2)).await;
    drop(other);
    s.stop().await;
}
