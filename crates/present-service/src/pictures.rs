//! Pictures of slides that are used again. A picture is found by everything that decides how it looks, so a changed
//! slide never finds the old one. Who may see it isn't known here: ask first (routes/files.rs, `render`).

use std::collections::HashMap;
use std::sync::Mutex;

use bytes::Bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::converter::ConvertedFile;

const MOST_BYTES: usize = 64 * 1024 * 1024;

pub type Key = [u8; 32];

/// The deck belongs to the key because an asset is only shown in its own deck.
pub fn key(deck: &str, json: &Value, slide: &str, width: u32, format: &str) -> Option<Key> {
    let slide = json["slides"]
        .as_array()?
        .iter()
        .find(|s| s["id"] == slide)?;
    let all = json!([
        deck,
        json["size"],
        json["theme"],
        json["master"],
        slide,
        width,
        format
    ]);
    Some(Sha256::digest(all.to_string()).into())
}

struct Kept {
    bytes: Bytes,
    content_type: String,
    used: u64,
}

#[derive(Default)]
struct Shelf {
    kept: HashMap<Key, Kept>,
    size: usize,
    clock: u64,
}

pub struct Pictures {
    shelf: Mutex<Shelf>,
    most: usize,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            shelf: Mutex::default(),
            most: MOST_BYTES,
        }
    }
}

impl Pictures {
    pub fn get(&self, key: &Key) -> Option<ConvertedFile> {
        let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
        shelf.clock += 1;
        let now = shelf.clock;
        let found = shelf.kept.get_mut(key)?;
        found.used = now;
        Some(ConvertedFile {
            bytes: found.bytes.clone(),
            content_type: found.content_type.clone(),
            ext: None,
            lasting: true,
        })
    }

    /// Keeps a picture that always looks the same. What was used longest ago makes room.
    pub fn keep(&self, key: Key, file: &ConvertedFile) {
        if !file.lasting || file.bytes.len() > self.most / 8 {
            return;
        }
        let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
        shelf.clock += 1;
        let kept = Kept {
            bytes: file.bytes.clone(),
            content_type: file.content_type.clone(),
            used: shelf.clock,
        };
        shelf.size += kept.bytes.len();
        if let Some(old) = shelf.kept.insert(key, kept) {
            shelf.size -= old.bytes.len();
        }
        while shelf.size > self.most {
            let Some(oldest) = shelf
                .kept
                .iter()
                .min_by_key(|(_, k)| k.used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some(old) = shelf.kept.remove(&oldest) {
                shelf.size -= old.bytes.len();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(size: usize, lasting: bool) -> ConvertedFile {
        ConvertedFile {
            bytes: vec![1; size].into(),
            content_type: "image/png".into(),
            ext: None,
            lasting,
        }
    }

    #[test]
    fn everything_that_changes_a_picture_changes_its_key() {
        let deck = json!({"title": "A", "size": {"width": 1920}, "theme": {"a": 1}, "master": {"elements": []},
            "slides": [{"id": "s1", "elements": []}, {"id": "s2", "elements": []}]});
        let first = key("d", &deck, "s1", 640, "png").unwrap();
        for (path, value) in [
            ("/size/width", json!(1000)),
            ("/theme/a", json!(2)),
            ("/master/elements", json!([1])),
            ("/slides/0/elements", json!([1])),
        ] {
            let mut changed = deck.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert_ne!(
                first,
                key("d", &changed, "s1", 640, "png").unwrap(),
                "{path}"
            );
        }
        assert_ne!(first, key("other", &deck, "s1", 640, "png").unwrap());
        assert_ne!(first, key("d", &deck, "s2", 640, "png").unwrap());
        assert_ne!(first, key("d", &deck, "s1", 641, "png").unwrap());
        assert_ne!(first, key("d", &deck, "s1", 640, "jpg").unwrap());
        let mut another = deck.clone();
        another["slides"][1]["elements"] = json!([1]);
        assert_eq!(
            first,
            key("d", &another, "s1", 640, "png").unwrap(),
            "another slide doesn't matter"
        );
        assert!(key("d", &deck, "gone", 640, "png").is_none());
    }

    #[test]
    fn it_has_a_limit_and_keeps_only_lasting_pictures() {
        let store = Pictures {
            shelf: Mutex::default(),
            most: 80,
        };
        store.keep([0; 32], &file(10, false));
        assert!(store.get(&[0; 32]).is_none());
        store.keep([0; 32], &file(11, true));
        assert!(store.get(&[0; 32]).is_none(), "one that is too large");
        for n in 1..=8 {
            store.keep([n; 32], &file(10, true));
            store.keep([n; 32], &file(10, true));
        }
        assert!(store.get(&[1; 32]).is_some());
        store.keep([9; 32], &file(10, true));
        assert!(store.get(&[1; 32]).is_some(), "used last");
        assert!(store.get(&[2; 32]).is_none(), "used longest ago");
        assert_eq!(store.shelf.lock().unwrap().size, 80);
    }
}
