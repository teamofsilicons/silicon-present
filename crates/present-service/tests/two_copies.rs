//! Two copies of the service on one database, with people in the same deck on both of them. Nobody may notice.
mod common;

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use common::*;
use serde_json::{Value, json};
use tokio::sync::mpsc::error::TryRecvError;
use uuid::Uuid;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, Map, MapRef, Out, ReadTxn, Text, TextRef, Transact, Update};

const SLIDE: &str = "s_shared";

async fn call(
    base: &str,
    method: &str,
    path: &str,
    who: &Person,
    body: Option<Value>,
) -> (u16, Value) {
    let mut r = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .bearer_auth(&who.token);
    if let Some(body) = body {
        r = r.json(&body);
    }
    let resp = r.send().await.unwrap();
    (
        resp.status().as_u16(),
        resp.json().await.unwrap_or(Value::Null),
    )
}

/// A deck with one slide that everyone types on, and the people who may.
async fn shared_deck(s: &Stack, people: usize) -> (String, Vec<Person>) {
    let owner = s.person("c:owner");
    let id = s.deck(&owner, "Together").await;
    let (status, r) = s
        .edits(
            &id,
            &owner,
            json!([{ "op": "add_slide", "slide": { "id": SLIDE, "notes": "" } }]),
        )
        .await;
    assert_eq!(status, 200, "{r}");
    let mut all = vec![owner];
    for i in 1..people {
        let handle = format!("c:typist{i}");
        let person = s.person(&handle);
        s.share("decks", &id, &all[0], &handle, "editor").await;
        all.push(person);
    }
    (id, all)
}

fn notes_of(doc: &Doc) -> TextRef {
    let slides: MapRef = doc.get_or_insert_map("slides");
    let txn = doc.transact();
    let Some(Out::YMap(slide)) = slides.get(&txn, SLIDE) else {
        panic!("the slide is missing")
    };
    let Some(Out::YText(notes)) = slide.get(&txn, "notes") else {
        panic!("the notes are missing")
    };
    notes
}

fn read(doc: &Doc) -> String {
    let notes = notes_of(doc);
    notes.get_string(&doc.transact())
}

/// Someone who types like a page does: never waits for others, takes in what they type meanwhile, and connects again
/// when the stream or a request fails.
struct Typist<'a> {
    name: String,
    who: &'a Person,
    /// The copy this one is connected to first; then the ones to try when that one is gone.
    copies: Vec<String>,
    client: LiveClient,
    reconnects: usize,
}

impl<'a> Typist<'a> {
    async fn start(name: String, deck: &str, who: &'a Person, copies: Vec<String>) -> Typist<'a> {
        let client = LiveClient::connect_at(&copies[0], deck, who, present_deck::new_doc()).await;
        Typist {
            name,
            who,
            copies,
            client,
            reconnects: 0,
        }
    }

    async fn again(&mut self) {
        self.reconnects += 1;
        self.copies.rotate_left(1);
        let doc = std::mem::replace(&mut self.client.doc, present_deck::new_doc());
        // Brings what this one lacks, and sends what the service lacks.
        self.client =
            LiveClient::connect_at(&self.copies[0], &self.client.deck.clone(), self.who, doc).await;
    }

    async fn take_in(&mut self) {
        loop {
            match self.client.sse.rx.try_recv() {
                Ok(ev) if ev.event == "update" => {
                    let update =
                        Update::decode_v1(&unb64(ev.data["update"].as_str().unwrap())).unwrap();
                    self.client.doc.transact_mut().apply_update(update).unwrap();
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.again().await,
            }
        }
    }

    async fn type_words(&mut self, words: usize) {
        for i in 0..words {
            self.take_in().await;
            let update = {
                let notes = notes_of(&self.client.doc);
                let mut txn = self.client.doc.transact_mut();
                let before = txn.state_vector();
                // Between two words of anyone, so that every word stays readable in the end.
                let text = notes.get_string(&txn);
                let places: Vec<usize> = text
                    .match_indices(' ')
                    .map(|(at, _)| at)
                    .chain([text.len()])
                    .collect();
                let at = places[rand::random::<u32>() as usize % places.len()];
                notes.insert(&mut txn, at as u32, &format!(" {}-{i}", self.name));
                txn.encode_diff_v1(&before)
            };
            let sent = reqwest::Client::new()
                .post(format!(
                    "{}/v1/decks/{}/updates",
                    self.client.base, self.client.deck
                ))
                .bearer_auth(&self.client.token)
                .json(&json!({ "update": b64(&update), "session": self.client.session }))
                .send()
                .await;
            match sent.map(|r| r.status().as_u16()) {
                Ok(200) => {}
                // Not known whether it was stored: connecting again finds out.
                Ok(500..=599) | Err(_) => self.again().await,
                Ok(other) => panic!("{} was refused with {other}", self.name),
            }
            tokio::time::sleep(Duration::from_millis(rand::random::<u64>() % 8)).await;
        }
    }
}

/// Everyone sees the same, nothing that was typed is missing or there twice, and the stored list has no gap.
async fn check_the_end(
    s: &Stack,
    deck: &str,
    typists: &mut [Typist<'_>],
    words: usize,
    copies: &[&str],
) {
    let wanted: BTreeSet<String> = typists
        .iter()
        .flat_map(|t| (0..words).map(move |i| format!("{}-{i}", t.name)))
        .collect();
    let mut same = false;
    for _ in 0..100 {
        for t in typists.iter_mut() {
            t.take_in().await;
        }
        let texts: HashSet<String> = typists.iter().map(|t| read(&t.client.doc)).collect();
        same = texts.len() == 1
            && texts.iter().next().unwrap().split_whitespace().count() == wanted.len();
        if same {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let text = read(&typists[0].client.doc);
    let found: Vec<String> = text.split_whitespace().map(String::from).collect();
    let missing: Vec<_> = wanted.iter().filter(|w| !found.contains(w)).collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
    assert_eq!(found.len(), wanted.len(), "something is there twice");
    assert!(same, "someone still sees something else");
    for base in copies {
        let (status, content) = call(
            base,
            "GET",
            &format!("/v1/decks/{deck}/content"),
            typists[0].who,
            None,
        )
        .await;
        assert_eq!(status, 200);
        let slide = content["slides"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == SLIDE)
            .unwrap();
        assert_eq!(slide["notes"], text.as_str(), "{base}");
    }
    let (count, first, last, seq): (i64, i64, i64, i64) = sqlx::query_as(
        "select count(*), min(u.seq), max(u.seq), max(d.seq) from deck_updates u join decks d on d.id = u.deck where d.id = $1",
    )
    .bind(deck)
    .fetch_one(&s.pool)
    .await
    .unwrap();
    assert_eq!((count, first, last), (seq, 1, seq), "the list has no gap");
    // What is stored gives the same deck, with and without the snapshot in the middle.
    let (_, rows): (i64, Vec<Vec<u8>>) = sqlx::query_as(
        "select count(*), array_agg(data order by seq) from deck_updates where deck = $1",
    )
    .bind(deck)
    .fetch_one(&s.pool)
    .await
    .unwrap();
    assert_eq!(
        read(&present_deck::doc_from_updates(rows.iter().map(Vec::as_slice)).unwrap()),
        text
    );
    assert_eq!(
        read(
            &present_service::store::doc_at(&s.state, deck, seq)
                .await
                .unwrap()
        ),
        text
    );
    assert!(seq >= 200, "enough changes for a snapshot: {seq}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn six_people_type_on_two_copies_and_end_with_the_same_text() {
    const WORDS: usize = 60;
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 6).await;
    let urls = [s.url.clone(), other.url.clone()];
    let mut typists = Vec::new();
    for (i, who) in people.iter().enumerate() {
        typists.push(
            Typist::start(
                format!("t{i}"),
                &deck,
                who,
                vec![urls[i % 2].clone(), urls[(i + 1) % 2].clone()],
            )
            .await,
        );
    }
    futures::future::join_all(typists.iter_mut().map(|t| t.type_words(WORDS))).await;
    check_the_end(&s, &deck, &mut typists, WORDS, &[&urls[0], &urls[1]]).await;
    assert_eq!(
        typists.iter().map(|t| t.reconnects).sum::<usize>(),
        0,
        "nobody had to connect again"
    );
    drop(typists);
    drop(other);
    s.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_typed_is_lost_when_a_copy_stops_in_the_middle() {
    const WORDS: usize = 60;
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 6).await;
    let urls = [s.url.clone(), other.url.clone()];
    let mut typists = Vec::new();
    for (i, who) in people.iter().enumerate() {
        // Whoever is on the copy that stops goes to the one that stays.
        typists.push(
            Typist::start(
                format!("t{i}"),
                &deck,
                who,
                vec![urls[i % 2].clone(), urls[0].clone()],
            )
            .await,
        );
    }
    let stop = async {
        for _ in 0..200 {
            let seq: i64 = sqlx::query_scalar("select seq from decks where id = $1")
                .bind(&deck)
                .fetch_one(&s.pool)
                .await
                .unwrap();
            if seq > 120 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        other.vanish().await;
    };
    let typing = futures::future::join_all(typists.iter_mut().map(|t| t.type_words(WORDS)));
    futures::join!(typing, stop);
    check_the_end(&s, &deck, &mut typists, WORDS, &[&urls[0]]).await;
    let again: Vec<usize> = typists.iter().map(|t| t.reconnects).collect();
    assert!(
        again.iter().step_by(2).all(|n| *n == 0) && again.iter().skip(1).step_by(2).all(|n| *n > 0),
        "{again:?}"
    );
    drop(typists);
    s.stop().await;
}

#[tokio::test]
async fn a_change_shows_on_the_other_copy_with_its_author_and_even_without_a_notice() {
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 2).await;
    let content = format!("/v1/decks/{deck}/content");
    let mut there =
        LiveClient::connect_at(&other.url, &deck, &people[1], present_deck::new_doc()).await;
    // Automatic and explicit summaries, the author and the tab arrive as if everyone were on one copy.
    let here = LiveClient::connect(&s, &deck, &people[0]).await;
    here.edit(json!([{ "op": "update_slide", "slide": SLIDE, "set": { "notes": "one" } }]))
        .await;
    let ev = there.receive().await;
    assert_eq!(
        (ev.data["version"].as_i64(), ev.data["summary"].as_str()),
        (Some(3), Some("changed slide 2")),
        "{}",
        ev.data
    );
    assert_eq!(
        (
            &ev.data["author"]["id"],
            &ev.data["session"],
            &ev.data["origin"]
        ),
        (&json!("c:owner"), &json!(here.session), &json!("edit"))
    );
    let body = json!({ "summary": "Said it better", "ops": [{ "op": "update_slide", "slide": SLIDE, "set": { "notes": "two" } }] });
    assert_eq!(
        call(
            &s.url,
            "POST",
            &format!("/v1/decks/{deck}/edits"),
            &people[0],
            Some(body)
        )
        .await
        .0,
        200
    );
    let ev = there.receive().await;
    assert_eq!(
        (ev.data["version"].as_i64(), &ev.data["touched"]),
        (Some(4), &json!([SLIDE]))
    );
    assert_eq!(read(&there.doc), "two");
    // What one copy has saved, the other can read at once.
    for (i, base) in [&s.url, &other.url, &other.url, &s.url, &other.url]
        .into_iter()
        .enumerate()
    {
        let text = format!("read {i}");
        let body =
            json!({ "ops": [{ "op": "update_slide", "slide": SLIDE, "set": { "notes": text } }] });
        assert_eq!(
            call(
                base,
                "POST",
                &format!("/v1/decks/{deck}/edits"),
                &people[0],
                Some(body)
            )
            .await
            .0,
            200
        );
        let elsewhere = if *base == s.url { &other.url } else { &s.url };
        assert_eq!(
            call(elsewhere, "GET", &content, &people[0], None).await.1["slides"][1]["notes"],
            text.as_str()
        );
    }
    while read(&there.doc) != "read 4" {
        there.receive().await;
    }
    // Stored without any notice, as when a copy stops between storing and telling.
    let doc = present_service::store::doc_at(&s.state, &deck, 9)
        .await
        .unwrap();
    let ops =
        json!([{ "op": "update_slide", "slide": SLIDE, "set": { "notes": "nobody was told" } }]);
    let (update, _) =
        present_deck::apply_ops_update(&doc, &present_deck::parse_ops(&ops).unwrap()).unwrap();
    sqlx::query("with x as (insert into deck_updates (deck, seq, data, author, origin) values ($1, 10, $2, $3, 'edit')) update decks set seq = 10 where id = $1")
        .bind(&deck).bind(&update).bind(people[0].uuid).execute(&s.pool).await.unwrap();
    for base in [&s.url, &other.url] {
        assert_eq!(
            call(base, "GET", &content, &people[0], None).await.1["slides"][1]["notes"],
            "nobody was told"
        );
    }
    there.receive().await;
    assert_eq!(read(&there.doc), "nobody was told");
    drop((here, there, other));
    s.stop().await;
}

#[tokio::test]
async fn open_decks_are_compared_every_few_seconds() {
    let s = Stack::start().await;
    let (deck, people) = shared_deck(&s, 1).await;
    let mut watching = LiveClient::connect(&s, &deck, &people[0]).await;
    let doc = present_service::store::doc_at(&s.state, &deck, 2)
        .await
        .unwrap();
    let ops =
        json!([{ "op": "update_slide", "slide": SLIDE, "set": { "notes": "found by looking" } }]);
    let (update, _) =
        present_deck::apply_ops_update(&doc, &present_deck::parse_ops(&ops).unwrap()).unwrap();
    sqlx::query("with x as (insert into deck_updates (deck, seq, data, author, origin) values ($1, 3, $2, $3, 'edit')) update decks set seq = 3 where id = $1")
        .bind(&deck).bind(&update).bind(people[0].uuid).execute(&s.pool).await.unwrap();
    let look = async {
        while let Some(ev) = watching.sse.rx.recv().await {
            if ev.event == "update" {
                return ev;
            }
        }
        panic!("the stream ended");
    };
    let ev = tokio::time::timeout(Duration::from_secs(8), look)
        .await
        .expect("nobody looked");
    assert_eq!(ev.data["version"], 3);
    drop(watching);
    s.stop().await;
}

#[tokio::test]
async fn people_see_each_other_across_copies() {
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 3).await;
    let presence = format!("/v1/decks/{deck}/presence");
    let mut ada = LiveClient::connect(&s, &deck, &people[0]).await;
    let bo = LiveClient::connect_at(&other.url, &deck, &people[1], present_deck::new_doc()).await;
    let at = |session: &str, x: f64| {
        Some(
            json!({ "session": session, "slide": SLIDE, "selection": [], "cursor": { "x": x, "y": 1.0 } }),
        )
    };
    // Bo's heartbeats reach the one copy and then the other. Ada sees every place, in order.
    for (i, base) in [&other.url, &s.url, &other.url].into_iter().enumerate() {
        assert_eq!(
            call(
                base,
                "POST",
                &presence,
                &people[1],
                at(&bo.session, i as f64)
            )
            .await
            .0,
            200
        );
        let ev = ada
            .sse
            .next_where("presence", |d| {
                d["session"] == bo.session.as_str() && d["cursor"]["x"] == i as f64
            })
            .await;
        assert_eq!(ev.data["account"]["id"], "c:typist1");
    }
    // Someone who comes later sees who is here, whichever copy they reach.
    call(&s.url, "POST", &presence, &people[0], at(&ada.session, 7.0)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for base in [&s.url, &other.url] {
        let mut late =
            LiveClient::connect_at(base, &deck, &people[2], present_deck::new_doc()).await;
        let here: BTreeSet<String> = [
            late.sse.next("presence").await,
            late.sse.next("presence").await,
        ]
        .iter()
        .map(|e| e.data["session"].as_str().unwrap().to_string())
        .collect();
        assert_eq!(
            here,
            BTreeSet::from([ada.session.clone(), bo.session.clone()])
        );
    }
    // A session belongs to one account and an account has at most eight, on all copies together.
    let taken = call(&s.url, "POST", &presence, &people[2], at(&bo.session, 0.0)).await;
    assert_eq!(
        (taken.0, taken.1["error"]["code"].as_str()),
        (403, Some("session_taken"))
    );
    for i in 0..8 {
        let base = if i % 2 == 0 { &s.url } else { &other.url };
        assert_eq!(
            call(
                base,
                "POST",
                &presence,
                &people[2],
                at(&format!("tab-{i}"), 0.0)
            )
            .await
            .0,
            200
        );
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    for base in [&s.url, &other.url] {
        assert_eq!(
            call(base, "POST", &presence, &people[2], at("tab-9", 0.0))
                .await
                .1["error"]["code"],
            "presence_limit"
        );
    }
    // Bo closes the page on the other copy.
    let session = bo.session.clone();
    drop(bo);
    ada.sse
        .next_where("presence_left", |d| d["session"] == session.as_str())
        .await;
    // Moving all the time is told at most ten times a second.
    let mut notices = sqlx::postgres::PgListener::connect(&database(&s.db_name))
        .await
        .unwrap();
    notices.listen("present_live").await.unwrap();
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        call(&s.url, "POST", &presence, &people[0], at(&ada.session, 1.0)).await;
        // Each call is a connection of its own, and a computer has only so many.
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut told = 0;
    while let Ok(n) = tokio::time::timeout(Duration::from_millis(100), notices.recv()).await {
        let payload = n.unwrap().payload().to_string();
        assert!(
            !payload.contains(&ada.session) && !payload.contains("cursor"),
            "only ids and numbers: {payload}"
        );
        told += 1;
    }
    assert!((2..=24).contains(&told), "{told} notices in two seconds");
    drop(notices);
    drop((ada, other));
    s.stop().await;
}

#[tokio::test]
async fn comments_settings_and_deletion_reach_the_other_copy() {
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 2).await;
    let owner = &people[0];
    let mut there =
        LiveClient::connect_at(&other.url, &deck, &people[1], present_deck::new_doc()).await;
    let (status, thread) = s
        .post(
            &format!("/v1/decks/{deck}/threads"),
            owner,
            json!({ "anchor": { "kind": "slide", "slide": SLIDE }, "body": "Shorter?" }),
        )
        .await;
    assert_eq!(status, 201, "{thread}");
    let ev = there.sse.next("comments").await;
    assert_eq!(
        (
            &ev.data["thread"]["id"],
            &ev.data["thread"]["comments"][0]["body"]
        ),
        (&thread["id"], &json!("Shorter?"))
    );
    assert_eq!(
        s.req(
            "PATCH",
            &format!("/v1/decks/{deck}"),
            Some(owner),
            Some(json!({ "title": "Renamed" }))
        )
        .await
        .0,
        200
    );
    there
        .sse
        .next_where("deck", |d| d["title"] == "Renamed")
        .await;
    assert_eq!(
        s.req(
            "PUT",
            &format!("/v1/decks/{deck}/public"),
            Some(owner),
            Some(json!({ "mode": "view" }))
        )
        .await
        .0,
        200
    );
    there
        .sse
        .next_where("deck", |d| d["publicMode"] == "view")
        .await;
    // Access that is taken away ends the stream on the other copy too.
    assert_eq!(
        s.req("DELETE", &format!("/v1/decks/{deck}"), Some(owner), None)
            .await
            .0,
        200
    );
    assert_eq!(
        s.req(
            "DELETE",
            &format!("/v1/decks/{deck}?permanent=true&confirm=Renamed"),
            Some(owner),
            None
        )
        .await
        .0,
        204
    );
    there
        .sse
        .next_where("deck", |d| d["role"].is_null() && d.get("role").is_some())
        .await;
    assert_eq!(
        call(
            &other.url,
            "GET",
            &format!("/v1/decks/{deck}/content"),
            owner,
            None
        )
        .await
        .0,
        404
    );
    drop((there, other));
    s.stop().await;
}

#[tokio::test]
async fn a_presentation_is_followed_on_the_other_copy() {
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 2).await;
    let (_, p) = s
        .post(
            &format!("/v1/decks/{deck}/presentations"),
            &people[0],
            json!({}),
        )
        .await;
    let pid = p["id"].as_str().unwrap();
    let path = format!("/v1/presentations/{pid}");
    let mut followers = Vec::new();
    for base in [&s.url, &other.url] {
        let mut f = Sse::connect(&format!("{base}{path}/live"), Some(&people[1].token)).await;
        assert_eq!(f.next("state").await.data["slideNumber"], 1);
        followers.push(f);
    }
    for (step, base) in [&s.url, &other.url, &other.url, &s.url]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            call(
                base,
                "PUT",
                &path,
                &people[0],
                Some(json!({ "slide": SLIDE, "step": step }))
            )
            .await
            .0,
            200
        );
        for f in &mut followers {
            let ev = f
                .next_where("state", |d| d["slide"] == SLIDE && d["step"] == step)
                .await;
            assert_eq!(ev.data["slideNumber"], 2);
        }
    }
    assert_eq!(
        call(&other.url, "DELETE", &path, &people[0], None).await.0,
        204
    );
    for f in &mut followers {
        f.next("ended").await;
    }
    drop((followers, other));
    s.stop().await;
}

#[tokio::test]
async fn a_ticket_works_on_any_copy_once_and_the_database_cannot_open_it() {
    let s = Stack::start().await;
    let other = s.another_copy().await;
    let (deck, people) = shared_deck(&s, 2).await;
    let live = format!("/v1/decks/{deck}/live");
    let ticket = async |base: &str, who: &Person| {
        let (status, given) = call(
            base,
            "POST",
            "/v1/tickets",
            who,
            Some(json!({ "method": "GET", "path": live })),
        )
        .await;
        assert_eq!(status, 201, "{given}");
        (
            given["ticket"].as_str().unwrap().to_string(),
            given["writes"]["ticket"].as_str().unwrap().to_string(),
        )
    };
    let (one, writes) = ticket(&s.url, &people[1]).await;
    // Ten at once, on both copies: exactly one gets in.
    let open = |base: &str| {
        reqwest::Client::new()
            .get(format!("{base}{live}?ticket={one}"))
            .header("origin", "http://web.test")
            .send()
    };
    let tries = futures::future::join_all(
        (0..10).map(|i| open(if i % 2 == 0 { &other.url } else { &s.url })),
    )
    .await;
    let answers: Vec<u16> = tries
        .iter()
        .map(|r| r.as_ref().unwrap().status().as_u16())
        .collect();
    assert_eq!(
        (
            answers.iter().filter(|a| **a == 200).count(),
            answers.iter().filter(|a| **a == 401).count()
        ),
        (1, 9),
        "{answers:?}"
    );
    drop(tries);
    let post = async |ticket: &str, base: &str, path: String| {
        let body = json!({ "session": "page", "slide": null, "selection": [], "cursor": null });
        reqwest::Client::new()
            .post(format!("{base}{path}"))
            .header("origin", "http://web.test")
            .header("x-present-ticket", ticket)
            .json(&body)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    for base in [&other.url, &s.url, &other.url] {
        assert_eq!(
            post(&writes, base, format!("/v1/decks/{deck}/presence")).await,
            200
        );
    }
    assert_eq!(post(&writes, &other.url, "/v1/tickets".into()).await, 403);

    // What is stored holds neither the ticket nor the token, and it can't be made to open something else.
    let rows: Vec<(Vec<u8>, Vec<u8>, Option<Uuid>)> =
        sqlx::query_as("select hash, sealed, account from browser_tickets")
            .fetch_all(&s.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1, "the used one is gone");
    let holds = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    let signature = people[1].token.rsplit('.').next().unwrap();
    for (hash, sealed, account) in &rows {
        assert_eq!(*account, Some(people[1].uuid));
        for what in [
            writes.as_bytes(),
            &hex::decode(&writes).unwrap(),
            signature.as_bytes(),
            people[1].token.as_bytes(),
        ] {
            assert!(!holds(hash, what) && !holds(sealed, what));
        }
    }
    let theirs = s.deck(&people[1], "Another").await;
    sqlx::query("update browser_tickets set deck = $1")
        .bind(&theirs)
        .execute(&s.pool)
        .await
        .unwrap();
    assert_eq!(
        post(&writes, &s.url, format!("/v1/decks/{theirs}/presence")).await,
        401
    );

    // Ended ones are refused, and one account never pushes out another's.
    let (_, late) = ticket(&s.url, &people[1]).await;
    sqlx::query("update browser_tickets set ends_at = now()")
        .execute(&s.pool)
        .await
        .unwrap();
    assert_eq!(
        post(&late, &other.url, format!("/v1/decks/{deck}/presence")).await,
        401
    );
    let (_, kept) = ticket(&s.url, &people[1]).await;
    let (_, first) = ticket(&s.url, &people[0]).await;
    for _ in 0..100 {
        ticket(&other.url, &people[0]).await;
    }
    assert_eq!(
        post(&first, &s.url, format!("/v1/decks/{deck}/presence")).await,
        401
    );
    assert_eq!(
        post(&kept, &s.url, format!("/v1/decks/{deck}/presence")).await,
        200
    );
    let mine: i64 = sqlx::query_scalar("select count(*) from browser_tickets where account = $1")
        .bind(people[0].uuid)
        .fetch_one(&s.pool)
        .await
        .unwrap();
    assert_eq!(mine, 200);
    drop(other);
    s.stop().await;
}
