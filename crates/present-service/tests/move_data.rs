//! `move-data`, with made-up files that look like the real ones. The bucket is a second folder here; the two copies test
//! (deploy/pods/two-copies.sh) runs the command against an S3 server.
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{Person, Stack};
use present_service::move_data::{Report, move_data};
use present_service::storage::Storage;
use serde_json::json;

async fn upload(s: &Stack, who: &Person, deck: &str, name: &str, bytes: Vec<u8>) -> String {
    let name: String = name.bytes().map(|b| format!("%{b:02X}")).collect();
    let r = s.http.post(format!("{}/v1/decks/{deck}/assets", s.url)).bearer_auth(&who.token).header("x-filename", name).header("content-type", "font/woff2").body(bytes).send().await.unwrap();
    assert_eq!(r.status(), 201);
    r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().to_string()
}

/// Every file below a folder with its content.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() { out.extend(files(&path)); } else { out.insert(path.clone(), std::fs::read(&path).unwrap()); }
    }
    out
}

async fn rows(s: &Stack) -> Vec<String> {
    let mut all: Vec<String> = sqlx::query_scalar("select a::text from assets a order by id").fetch_all(&s.pool).await.unwrap();
    all.extend(sqlx::query_scalar::<_, String>("select f::text from theme_fonts f order by id").fetch_all(&s.pool).await.unwrap());
    all
}

#[tokio::test]
async fn copies_everything_once_and_stops_at_a_difference() {
    let s = Stack::start().await;
    let ada = s.person("c:ada");
    let deck = s.deck(&ada, "Old deck").await;
    let old = s.state.cfg.data_dir.clone().unwrap();
    let bucket = old.with_extension("bucket");
    let to = Storage::Folder(bucket.clone());

    let long = format!("{} Ünïcödé.png", "very long name ".repeat(16));
    let font = upload(&s, &ada, &deck, "Brand 🎨.woff2", vec![7; 200_000]).await;
    let photo = upload(&s, &ada, &deck, &long, b"photo".to_vec()).await;
    upload(&s, &ada, &deck, "👩🏽‍💻📊.csv", "naïve,🙂\n".as_bytes().to_vec()).await;
    // Today's service refuses an empty file; an old row may still have one.
    std::fs::write(old.join("assets/emptyFile111"), b"").unwrap();
    sqlx::query("insert into assets (id, deck, owner, uploaded_by, filename, content_type, size, sha256) values ('emptyFile111', $1, $2, $2, '', '', 0, encode(sha256(''), 'hex'))")
        .bind(&deck).bind(ada.uuid).execute(&s.pool).await.unwrap();
    // A theme that keeps its own copy of the font.
    let mut theme = s.content(&deck, &ada).await["theme"].clone();
    theme["customFonts"] = json!([{ "family": "Brand", "src": format!("asset:{font}") }]);
    let (status, body) = s.edits(&deck, &ada, json!([{ "op": "update_deck", "set": { "theme": theme } }])).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = s.post("/v1/themes", &ada, json!({ "deck": deck, "name": "Brand" })).await;
    assert_eq!(status, 201, "{body}");
    // Files nobody mentions stay where they are.
    std::fs::write(old.join("assets/leftOver1111"), b"of a deleted deck").unwrap();
    std::fs::write(old.join("theme-fonts/note.txt"), b"not ours").unwrap();

    let (before, before_rows) = (files(&old), rows(&s).await);
    let first = move_data(&s.pool, &old, &to).await.unwrap();
    let bytes = 200_000 * 2 + 5 + "naïve,🙂\n".len() as u64;
    assert_eq!(first, Report { files: 5, bytes, copied: 5, not_mentioned: 2 });
    let copied = files(&bucket);
    assert_eq!(copied.len(), 5);
    for (path, content) in &copied {
        assert_eq!(before.get(&old.join(path.strip_prefix(&bucket).unwrap())), Some(content), "{path:?}");
    }
    // Again: nothing doubles, nothing is written.
    let when = std::fs::metadata(bucket.join("assets").join(&photo)).unwrap().modified().unwrap();
    assert_eq!(move_data(&s.pool, &old, &to).await.unwrap(), Report { copied: 0, ..first });
    assert_eq!(files(&bucket), copied);
    assert_eq!(std::fs::metadata(bucket.join("assets").join(&photo)).unwrap().modified().unwrap(), when);

    // A file that changed in the folder is not copied, and one that is wrong in the bucket is not replaced.
    std::fs::write(bucket.join("assets").join(&photo), b"PHOTO").unwrap();
    let e = move_data(&s.pool, &old, &to).await.unwrap_err().to_string();
    assert!(e.contains(&photo) && e.contains("the bucket has 5 bytes"), "{e}");
    assert_eq!(std::fs::read(bucket.join("assets").join(&photo)).unwrap(), b"PHOTO");
    std::fs::remove_file(bucket.join("assets").join(&photo)).unwrap();
    std::fs::write(old.join("assets").join(&photo), b"other").unwrap();
    let e = move_data(&s.pool, &old, &to).await.unwrap_err().to_string();
    assert!(e.contains(&photo) && e.contains("not the one the database describes"), "{e}");
    assert!(!bucket.join("assets").join(&photo).exists());
    // A missing file is an error too, but every other file still gets copied.
    std::fs::remove_file(old.join("assets").join(&photo)).unwrap();
    std::fs::remove_file(bucket.join("assets").join(&font)).unwrap();
    let e = move_data(&s.pool, &old, &to).await.unwrap_err().to_string();
    assert!(e.contains(&photo) && e.contains("neither the folder nor the bucket"), "{e}");
    assert!(bucket.join("assets").join(&font).exists());
    // Put back, it all fits again. The folder and the rows are exactly as they were.
    std::fs::write(old.join("assets").join(&photo), b"photo").unwrap();
    assert_eq!(move_data(&s.pool, &old, &to).await.unwrap(), Report { copied: 1, ..first });
    assert_eq!(files(&old), before);
    assert_eq!(rows(&s).await, before_rows);
    assert!(move_data(&s.pool, &old.join("nowhere"), &to).await.is_err());
    std::fs::remove_dir_all(bucket).unwrap();
}
