//! Emails Present sends itself: invites to addresses that have no Silicon Accounts account yet (Accounts doesn't
//! send app invites) and reports to the team. Through Postmark when `PRESENT_POSTMARK_TOKEN` is set, otherwise the
//! message is kept in `email_outbox` (state `not_configured`) — that is what tests read. The key makes a retried
//! request queue each email once.
//!
//! A worker in every copy of the service sends what is queued. It takes one email at a time and holds it for
//! `LEASE_SECONDS`; if the copy dies in between, another one sends it after that. Only rows with a `next_attempt_at` are ever
//! taken: emails from before this worker have none and stay as they are (migrations/0009_email_worker.sql).
//! Postmark has no way to recognise a repeated request, so an email whose answer got lost can arrive twice.

use std::time::Duration;

use serde_json::json;

use crate::state::AppState;

/// Longer than one attempt can take (`SEND_TIMEOUT`).
const LEASE_SECONDS: f64 = 120.0;
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ATTEMPTS: i32 = 10;

pub async fn queue_email(
    state: &AppState,
    key: &str,
    to: &str,
    subject: &str,
    body: &str,
) -> Result<(), sqlx::Error> {
    let configured = state.cfg.postmark_token.is_some();
    let inserted: Option<i64> = sqlx::query_scalar(
        "insert into email_outbox (idempotency_key, to_email, subject, body, state, next_attempt_at)
         values ($1, $2, $3, $4, $5::text, case when $5::text = 'pending' then now() end)
         on conflict (idempotency_key) do nothing returning id",
    )
    .bind(key)
    .bind(to)
    .bind(subject)
    .bind(body)
    .bind(if configured { "pending" } else { "not_configured" })
    .fetch_optional(&state.pool)
    .await?;
    if configured && inserted.is_some() {
        state.mail_notify.notify_one();
    }
    if let Some(id) = inserted.filter(|_| !configured) {
        tracing::info!("email {id} kept in email_outbox (no PRESENT_POSTMARK_TOKEN)");
    }
    Ok(())
}

/// 10 s, 20 s, 40 s … at most an hour.
fn backoff(attempts: i32) -> f64 {
    (5 * 2i64.pow(attempts.clamp(1, 10) as u32)).min(3600) as f64
}

/// Whether trying again can help, and what went wrong. Never the address or the text.
async fn send(
    state: &AppState,
    token: &str,
    to: &str,
    subject: &str,
    body: &str,
) -> Result<(), (bool, String)> {
    let answer = state
        .http
        .post(format!("{}/email", state.cfg.postmark_url))
        .timeout(SEND_TIMEOUT)
        .header("X-Postmark-Server-Token", token)
        .header("Accept", "application/json")
        .json(&json!({ "From": state.cfg.mail_from, "To": to, "Subject": subject, "TextBody": body, "MessageStream": "outbound" }))
        .send()
        .await
        .map_err(|e| (true, e.without_url().to_string()))?;
    let status = answer.status();
    if status.is_success() {
        return Ok(());
    }
    Err((
        status.is_server_error() || matches!(status.as_u16(), 408 | 429),
        format!("Postmark answered {status}"),
    ))
}

/// Sends every due email once. Returns how many were sent.
pub async fn deliver_due(state: &AppState) -> Result<usize, sqlx::Error> {
    let Some(token) = &state.cfg.postmark_token else {
        return Ok(0);
    };
    // An invite that comes days late confuses more than it helps.
    sqlx::query("update email_outbox set state = 'failed', last_error = 'Not sent within 3 days'
        where state = 'pending' and next_attempt_at is not null and created_at < now() - interval '3 days'")
        .execute(&state.pool).await?;
    let mut sent = 0;
    while !state.stopping.is_cancelled() {
        let due: Option<(i64, String, String, String, i32)> = sqlx::query_as(
            "update email_outbox set next_attempt_at = now() + make_interval(secs => $1), attempts = attempts + 1
             where id = (select id from email_outbox where state = 'pending' and next_attempt_at <= now()
                         order by next_attempt_at, id limit 1 for update skip locked)
             returning id, to_email, subject, body, attempts",
        )
        .bind(LEASE_SECONDS)
        .fetch_optional(&state.pool)
        .await?;
        let Some((id, to, subject, body, attempts)) = due else {
            break;
        };
        match send(state, token, &to, &subject, &body).await {
            Ok(()) => {
                sqlx::query("update email_outbox set state = 'sent', last_error = null, sent_at = now() where id = $1").bind(id).execute(&state.pool).await?;
                sent += 1;
            }
            Err((again, what)) => {
                let give_up = !again || attempts >= MAX_ATTEMPTS;
                tracing::warn!(
                    "email {id} was not sent (attempt {attempts}{}): {what}",
                    if give_up { ", the last" } else { "" }
                );
                sqlx::query("update email_outbox set state = $2, last_error = $3, next_attempt_at = now() + make_interval(secs => $4) where id = $1")
                    .bind(id)
                    .bind(if give_up { "failed" } else { "pending" })
                    .bind(what)
                    .bind(backoff(attempts))
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(sent)
}

/// The email worker: wakes on every queued email and when a failed one is due again, until this copy stops.
pub async fn run_worker(state: AppState) {
    if state.cfg.postmark_token.is_none() {
        return;
    }
    while !state.stopping.is_cancelled() {
        if let Err(e) = deliver_due(&state).await {
            tracing::warn!("email outbox: {e}");
        }
        let pause = crate::tings::pause(&state, "select extract(epoch from min(next_attempt_at) - now())::float8 from email_outbox where state = 'pending' and next_attempt_at is not null").await;
        tokio::select! {
            () = state.stopping.cancelled() => {}
            () = state.mail_notify.notified() => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}
