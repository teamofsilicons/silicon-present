//! The API description (docs/openapi.json) names every call of the service, and no other.

mod common;

use std::collections::BTreeSet;

use common::*;
use serde_json::Value;

/// Every path that the service's own source gives to its router.
fn paths() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/routes")).unwrap() {
        let source: String = std::fs::read_to_string(file.unwrap().path())
            .unwrap()
            .split_whitespace()
            .collect();
        for part in source
            .split(".route(")
            .chain(source.split("Router::new().route("))
            .skip(1)
        {
            if let Some(path) = part.strip_prefix('"') {
                found.insert(path.split('"').next().unwrap().to_owned());
            } else if let Some(rest) = part.strip_prefix("concat!($prefix,\"") {
                for prefix in ["/v1/decks", "/v1/folders"] {
                    found.insert(format!("{prefix}{}", rest.split('"').next().unwrap()));
                }
            }
        }
    }
    found.retain(|p| p.starts_with('/'));
    found
}

#[tokio::test]
async fn it_names_every_call_and_no_other() {
    let s = Stack::start().await;
    let doc: Value = serde_json::from_str(include_str!("../../../docs/openapi.json")).unwrap();
    // Paths with an address of their own belong to the website.
    let described: BTreeSet<String> = doc["paths"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, p)| p.get("servers").is_none())
        .map(|(p, _)| p.clone())
        .collect();
    let mut known = paths();
    assert!(known.len() > 50, "the source was read: {known:?}");
    // It describes everything but itself.
    known.remove("/openapi.json");
    let described_too: BTreeSet<String> = described
        .iter()
        .filter(|p| *p != "/openapi.json")
        .cloned()
        .collect();
    assert_eq!(known, described_too);

    // Access to a deck is checked before the method, so this needs a deck that is there.
    let ada = s.person("c:ada");
    let deck = s.deck(&ada, "Described").await;
    for path in &known {
        let deck_path = path.starts_with("/v1/decks/{id}");
        let real: String = path
            .split('/')
            .enumerate()
            .map(|(n, part)| match part.starts_with('{') {
                true if deck_path && n == 3 => &deck,
                true => "1",
                false => part,
            })
            .collect::<Vec<_>>()
            .join("/");
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let url = format!("{}{real}", s.url);
            let r = s
                .http
                .request(method.parse().unwrap(), url)
                .bearer_auth(&ada.token)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            assert_eq!(
                status != 405,
                doc["paths"][path].get(method.to_lowercase()).is_some(),
                "{method} {path} answered {status}"
            );
        }
    }
    s.stop().await;
}
