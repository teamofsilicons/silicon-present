//! A database of the version that was live before the pods (migrations 1 to 8), with data in it, brought up to this one.
mod common;

use common::*;
use serde_json::{Value, json};

/// How many rows each table has, and a checksum of them, without the columns that this version added.
async fn rows(pool: &sqlx::PgPool) -> Vec<(String, i64, Option<String>)> {
    let tables: Vec<String> = sqlx::query_scalar(
        "select tablename::text from pg_tables where schemaname = 'public'
           and tablename not in ('_sqlx_migrations', 'live_presence', 'browser_tickets') order by 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut found = Vec::new();
    for table in tables {
        let added = match table.as_str() {
            "deck_updates" => "session",
            "email_outbox" => "next_attempt_at",
            _ => "",
        };
        let sql = format!("select count(*), md5(string_agg(kept, ',' order by kept)) from (select (to_jsonb(t) - '{added}')::text as kept from \"{table}\" t) r");
        let (count, sum) = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_one(pool).await.unwrap();
        found.push((table, count, sum));
    }
    found
}

#[tokio::test]
async fn migrating_the_live_versions_database_keeps_every_row() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    s.person("c:bob");
    let deck = s.deck(&ada, "From before 🙂").await;
    let (status, r) = s.edits(&deck, &ada, json!([{ "op": "add_slide", "slide": { "id": "s_before", "notes": "kept 🙂" } }])).await;
    assert_eq!(status, 200, "{r}");
    s.share("decks", &deck, &ada, "c:bob", "editor").await;
    s.share("decks", &deck, &ada, "guest@example.com", "viewer").await;
    let (status, r) = s.post("/v1/folders", &ada, json!({ "name": "Folder" })).await;
    assert_eq!(status, 201, "{r}");
    let before = s.content(&deck, &ada).await;
    // Nothing works on this database any more, and it is taken back to what the live version has.
    s.state.stopping.cancel();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    sqlx::raw_sql(
        "alter table deck_updates drop column session;
         alter table email_outbox drop column next_attempt_at;
         drop table live_presence;
         drop table browser_tickets;
         delete from _sqlx_migrations where version > 8;
         insert into email_outbox (idempotency_key, to_email, subject, body, state) values ('old', 'old@example.com', 'Old', 'Old', 'pending')",
    )
    .execute(&s.pool)
    .await
    .unwrap();
    let old = rows(&s.pool).await;
    for table in ["accounts", "decks", "deck_updates", "access", "folders", "events", "email_outbox"] {
        assert!(old.iter().any(|(name, count, _)| name == table && *count > 0), "nothing in {table}: {old:?}");
    }

    let url = database(&s.db_name);
    present_service::migrate(&url).await.unwrap();
    present_service::migrate(&url).await.unwrap();
    assert_eq!(rows(&s.pool).await, old);

    // The new version shows the old deck, and it can be edited.
    let new = s.another_copy().await;
    let content = format!("{}/v1/decks/{deck}/content", new.url);
    let read = || async { s.http.get(&content).bearer_auth(&ada.token).send().await.unwrap().json::<Value>().await.unwrap() };
    assert_eq!(read().await, before);
    let edit = json!({ "ops": [{ "op": "add_slide", "slide": { "id": "s_after" } }] });
    let r = s.http.post(format!("{}/v1/decks/{deck}/edits", new.url)).bearer_auth(&ada.token).json(&edit).send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    assert_eq!(read().await["version"], before["version"].as_i64().unwrap() + 1);
    // An email that waited is not sent now: the old version may have sent it.
    let waiting: (String, i32, bool) = sqlx::query_as("select state, attempts, next_attempt_at is null from email_outbox where idempotency_key = 'old'").fetch_one(&s.pool).await.unwrap();
    assert_eq!(waiting, ("pending".into(), 0, true));
}
