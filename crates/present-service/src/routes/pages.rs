//! Lists in pages: `?limit=` gives that many items and `next`, and `?cursor=<next>` continues after the last one.
//! Without `limit` a list stays whole.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{ApiError, ApiResult};

const MOST: usize = 200;

pub struct Page<K> {
    limit: Option<usize>,
    after: Option<K>,
}

impl<K: Ord + Serialize + DeserializeOwned> Page<K> {
    pub fn new(limit: Option<usize>, cursor: Option<&str>) -> ApiResult<Self> {
        if limit.is_some_and(|n| !(1..=MOST).contains(&n)) {
            return Err(ApiError::bad_request(
                "invalid_limit",
                format!("`limit` must be from 1 to {MOST}."),
                "Leave it out to get the whole list.",
            ));
        }
        let read = |c: &str| serde_json::from_slice(&URL_SAFE_NO_PAD.decode(c).ok()?).ok();
        let after = match cursor.filter(|c| !c.is_empty()) {
            None => None,
            Some(c) => Some(read(c).ok_or_else(|| {
                ApiError::bad_request(
                    "invalid_cursor",
                    "This cursor doesn't belong to this list.",
                    "Send the `next` of the page before, or no cursor for the first page.",
                )
            })?),
        };
        Ok(Self { limit, after })
    }

    /// What may be on this page, in the order of the pages.
    pub fn rest<T>(&self, mut rows: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
        if self.limit.is_some() || self.after.is_some() {
            rows.sort_by_cached_key(&key);
            if let Some(after) = &self.after {
                rows.retain(|row| key(row) > *after);
            }
        }
        rows
    }

    /// Whether the page has one more than it shows. That one only proves that there is a next page.
    pub fn is_full(&self, found: usize) -> bool {
        self.limit.is_some_and(|limit| found > limit)
    }

    /// Cuts the page and adds `next` to the answer: null on the last page, and absent in a whole list.
    pub fn finish<T>(
        &self,
        found: &mut Vec<T>,
        answer: &mut serde_json::Value,
        key: impl Fn(&T) -> K,
    ) {
        let Some(limit) = self.limit else { return };
        let more = self.is_full(found.len());
        found.truncate(limit);
        let next = found
            .last()
            .filter(|_| more)
            .and_then(|last| serde_json::to_vec(&key(last)).ok());
        answer["next"] = serde_json::json!(next.map(|n| URL_SAFE_NO_PAD.encode(n)));
    }
}
