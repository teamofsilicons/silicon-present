//! Deck and folder lists in pages.

mod common;

use common::*;
use serde_json::{Value, json};

/// Reads a list page by page. Gives the ids and the number of pages.
async fn all(
    s: &Stack,
    path: &str,
    kind: &str,
    limit: usize,
    who: &Person,
) -> (Vec<String>, usize) {
    let (mut ids, mut pages, mut cursor) = (Vec::new(), 0, String::new());
    loop {
        let (status, page) = s
            .get(&format!("{path}&limit={limit}&cursor={cursor}"), Some(who))
            .await;
        assert_eq!(status, 200, "{page}");
        pages += 1;
        let items = page[kind].as_array().unwrap();
        assert!(items.len() <= limit);
        ids.extend(items.iter().map(|d| d["id"].as_str().unwrap().to_owned()));
        match &page["next"] {
            Value::String(next) => cursor = next.clone(),
            other => {
                assert!(other.is_null() && page.as_object().unwrap().contains_key("next"));
                return (ids, pages);
            }
        }
    }
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn pages_together_are_the_whole_list() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let bob = s.person("c:bob");
    for n in 0..7 {
        let id = s.deck(&ada, &format!("Deck {n}")).await;
        s.share("decks", &id, &ada, &bob.handle, "viewer").await;
        let (status, folder) = s
            .post(
                "/v1/folders",
                &ada,
                json!({ "name": if n % 2 == 0 { "Same" } else { "other" } }),
            )
            .await;
        assert_eq!(status, 201);
        s.share(
            "folders",
            folder["id"].as_str().unwrap(),
            &ada,
            &bob.handle,
            "viewer",
        )
        .await;
    }
    // Some with exactly the same time.
    sqlx::query(
        "update decks set updated_at = now() where title in ('Deck 1', 'Deck 2', 'Deck 3')",
    )
    .execute(&s.pool)
    .await
    .unwrap();
    for (who, scope) in [(&ada, "mine"), (&bob, "shared")] {
        for kind in ["decks", "folders"] {
            let path = format!("/v1/{kind}?scope={scope}");
            let (_, whole) = s.get(&path, Some(who)).await;
            assert!(whole.get("next").is_none(), "a whole list looks as before");
            let mut whole = ids(&whole[kind]);
            assert_eq!(whole.len(), 7);
            let (mut paged, pages) = all(&s, &path, kind, 3, who).await;
            assert_eq!(pages, 3);
            whole.sort();
            paged.sort();
            assert_eq!(paged, whole, "{kind} {scope}");
            assert_eq!(
                all(&s, &path, kind, 7, who).await.1,
                1,
                "no empty page at the end"
            );
        }
    }
    // Newest first, like the whole list.
    let (_, page) = s.get("/v1/decks?limit=2", Some(&ada)).await;
    assert!(
        page["decks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| ["Deck 1", "Deck 2", "Deck 3"].contains(&d["title"].as_str().unwrap()))
    );
    s.stop().await;
}

#[tokio::test]
async fn a_deck_that_goes_between_two_pages_hides_no_other() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let mut left = Vec::new();
    for n in 0..5 {
        left.push(s.deck(&ada, &format!("Deck {n}")).await);
    }
    let (_, first) = s.get("/v1/decks?limit=2", Some(&ada)).await;
    let seen = ids(&first["decks"]);
    // The very one the cursor names.
    s.req(
        "DELETE",
        &format!("/v1/decks/{}", seen[1]),
        Some(&ada),
        None,
    )
    .await;
    let (_, second) = s
        .get(
            &format!(
                "/v1/decks?limit=10&cursor={}",
                first["next"].as_str().unwrap()
            ),
            Some(&ada),
        )
        .await;
    left.retain(|id| !seen.contains(id));
    left.reverse();
    assert_eq!(ids(&second["decks"]), left);
    for (query, code) in [
        ("limit=0", "invalid_limit"),
        ("limit=201", "invalid_limit"),
        ("limit=2&cursor=nonsense", "invalid_cursor"),
        ("limit=many", "invalid_query"),
    ] {
        let (status, body) = s.get(&format!("/v1/decks?{query}"), Some(&ada)).await;
        assert_eq!(
            (status, body["error"]["code"].as_str().unwrap()),
            (400, code),
            "{query}"
        );
    }
    s.stop().await;
}
