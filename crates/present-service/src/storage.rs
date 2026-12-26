//! Where uploaded files live: deck assets and the fonts of custom themes. One private S3 bucket in production, a folder
//! for local development and the tests. Nothing is ever held whole in memory: what comes in goes out in parts of
//! `PART` bytes, whatever the size of the file.
//!
//! A file's name is always `<kind>/<id>` with an id this service made (ids.rs) and found in its database. Nothing here
//! lists names, and no name comes from a request.

use std::path::{Path, PathBuf};

use aws_sdk_s3::Client;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::{CompletedMultipartUpload, CompletedPart};
use bytes::{Bytes, BytesMut};
use futures::stream::{BoxStream, Stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::OnceCell;

/// How much of an upload is held at a time. S3 takes parts from 5 MB, and at most 10,000 of them.
const PART: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// More bytes came than allowed. Nothing was kept.
    #[error("the file is larger than allowed")]
    TooLarge,
    /// Whoever sends the bytes stopped in the middle. Nothing was kept.
    #[error("the file did not arrive completely: {0}")]
    Incomplete(String),
    #[error("{0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, StorageError>;

fn unavailable(doing: &str, e: impl std::fmt::Display) -> StorageError {
    StorageError::Unavailable(format!("{doing}: {e}"))
}

/// The SDK's own text for a failed call is only "service error"; this adds the reason.
fn s3_error<E: std::error::Error>(doing: &str, e: E) -> StorageError {
    unavailable(doing, aws_sdk_s3::error::DisplayErrorContext(e))
}

/// The name of one stored file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    fn new(kind: &str, id: &str) -> Result<Self> {
        // Our ids are letters and digits. Anything else could name another place, so it names nothing.
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(StorageError::Unavailable("that is not the id of a stored file".into()));
        }
        Ok(Self(format!("{kind}/{id}")))
    }

    pub fn asset(id: &str) -> Result<Self> {
        Self::new("assets", id)
    }

    pub fn theme_font(id: &str) -> Result<Self> {
        Self::new("theme-fonts", id)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What was written, counted and hashed on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub size: u64,
    pub sha256: String,
}

/// A stored file, read as it is needed.
pub struct Object {
    pub size: u64,
    pub body: BoxStream<'static, std::io::Result<Bytes>>,
}

impl Object {
    /// Reads all of it, only to count and hash it.
    pub async fn check(mut self) -> Result<Stored> {
        let mut tally = Tally::default();
        while let Some(chunk) = self.body.next().await {
            tally.add(&chunk.map_err(|e| unavailable("reading a stored file", e))?);
        }
        Ok(tally.done())
    }
}

#[derive(Default)]
struct Tally {
    size: u64,
    hash: Sha256,
}

impl Tally {
    fn add(&mut self, chunk: &[u8]) {
        self.size += chunk.len() as u64;
        self.hash.update(chunk);
    }

    fn done(self) -> Stored {
        Stored { size: self.size, sha256: hex::encode(self.hash.finalize()) }
    }
}

pub enum Storage {
    Folder(PathBuf),
    Bucket(Bucket),
}

pub struct Bucket {
    name: String,
    /// An S3-compatible server instead of S3 itself (tests).
    endpoint: Option<String>,
    client: OnceCell<Client>,
}

impl Bucket {
    pub fn new(name: String, endpoint: Option<String>) -> Self {
        Self { name, endpoint, client: OnceCell::new() }
    }

    /// Signs in the way every AWS program does: environment, a role for the pod or the machine. Never with keys of ours.
    async fn client(&self) -> &Client {
        self.client
            .get_or_init(|| async {
                let shared = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
                let mut own = aws_sdk_s3::config::Builder::from(&shared);
                if let Some(endpoint) = &self.endpoint {
                    // Such servers have no address of their own for each bucket, and often no region.
                    own = own.endpoint_url(endpoint).force_path_style(true);
                    if shared.region().is_none() {
                        own = own.region(aws_sdk_s3::config::Region::new("us-east-1"));
                    }
                }
                Client::from_conf(own.build())
            })
            .await
    }
}

/// An upload in parts. One that is given up, also because its request went away, is removed.
struct Parts {
    client: Client,
    bucket: String,
    key: String,
    id: String,
    done: Vec<CompletedPart>,
    finished: bool,
}

impl Parts {
    async fn start(bucket: &Bucket, key: &Key) -> Result<Self> {
        let client = bucket.client().await.clone();
        let started = client.create_multipart_upload().bucket(&bucket.name).key(key.as_str()).send().await.map_err(|e| s3_error("starting an upload to S3", e))?;
        let id = started.upload_id().ok_or_else(|| unavailable("starting an upload to S3", "it has no id"))?.to_string();
        Ok(Self { client, bucket: bucket.name.clone(), key: key.as_str().to_string(), id, done: Vec::new(), finished: false })
    }

    async fn add(&mut self, part: Bytes) -> Result<()> {
        let number = self.done.len() as i32 + 1;
        let sent = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(&self.id)
            .part_number(number)
            .body(ByteStream::from(part))
            .send()
            .await
            .map_err(|e| s3_error("sending a part of a file to S3", e))?;
        // S3 compares each part's checksum again when it puts the file together.
        self.done.push(
            CompletedPart::builder()
                .part_number(number)
                .set_e_tag(sent.e_tag().map(str::to_string))
                .set_checksum_crc32(sent.checksum_crc32().map(str::to_string))
                .build(),
        );
        Ok(())
    }

    async fn finish(mut self) -> Result<()> {
        let all = CompletedMultipartUpload::builder().set_parts(Some(std::mem::take(&mut self.done))).build();
        self.client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(&self.id)
            .multipart_upload(all)
            .send()
            .await
            .map_err(|e| s3_error("finishing an upload to S3", e))?;
        self.finished = true;
        Ok(())
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let abort = self.client.abort_multipart_upload().bucket(&self.bucket).key(&self.key).upload_id(&self.id);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = abort.send().await;
            });
        }
    }
}

/// A file that is being written under another name, and goes away unless it gets its real one.
struct Unfinished(Option<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Storage {
    /// The bucket when one is set, otherwise the folder.
    pub fn new(cfg: &crate::Config) -> Self {
        match (&cfg.files_bucket, &cfg.data_dir) {
            (Some(name), _) => Self::Bucket(Bucket::new(name.clone(), cfg.files_endpoint.clone())),
            (None, Some(dir)) => Self::Folder(dir.clone()),
            (None, None) => unreachable!("the settings name a bucket or a folder"),
        }
    }

    /// Writes a file. It exists only once all of it has arrived: whoever reads it never sees half of it.
    pub async fn put_stream<S>(&self, key: &Key, body: S) -> Result<Stored>
    where
        S: Stream<Item = Result<Bytes>> + Send,
    {
        let mut body = std::pin::pin!(body);
        let mut tally = Tally::default();
        match self {
            Self::Folder(dir) => {
                let path = dir.join(key.as_str());
                let folder = path.parent().expect("a key has a kind and an id");
                tokio::fs::create_dir_all(folder).await.map_err(|e| unavailable("creating the folder for files", e))?;
                let partial = folder.join(format!(".{}.part", crate::ids::new_id()));
                let mut unfinished = Unfinished(Some(partial.clone()));
                let mut file = tokio::fs::File::create(&partial).await.map_err(|e| unavailable("writing a file", e))?;
                while let Some(chunk) = body.next().await {
                    let chunk = chunk?;
                    tally.add(&chunk);
                    file.write_all(&chunk).await.map_err(|e| unavailable("writing a file", e))?;
                }
                file.sync_all().await.map_err(|e| unavailable("writing a file", e))?;
                tokio::fs::rename(&partial, &path).await.map_err(|e| unavailable("writing a file", e))?;
                unfinished.0 = None;
            }
            Self::Bucket(bucket) => {
                let mut held = BytesMut::new();
                let mut parts: Option<Parts> = None;
                while let Some(chunk) = body.next().await {
                    let mut chunk = chunk?;
                    tally.add(&chunk);
                    while !chunk.is_empty() {
                        let some = chunk.split_to(chunk.len().min(PART - held.len()));
                        held.extend_from_slice(&some);
                        if held.len() == PART {
                            if parts.is_none() {
                                parts = Some(Parts::start(bucket, key).await?);
                            }
                            if let Some(parts) = &mut parts {
                                parts.add(held.split().freeze()).await?;
                            }
                        }
                    }
                }
                match parts {
                    Some(mut parts) => {
                        if !held.is_empty() {
                            parts.add(held.freeze()).await?;
                        }
                        parts.finish().await?;
                    }
                    None => {
                        let body = ByteStream::from(held.freeze());
                        bucket.client().await.put_object().bucket(&bucket.name).key(key.as_str()).body(body).send().await.map_err(|e| s3_error("writing a file to S3", e))?;
                    }
                }
            }
        }
        Ok(tally.done())
    }

    /// Writes bytes that are in memory anyway (what the converter hands over).
    pub async fn put(&self, key: &Key, bytes: Bytes) -> Result<Stored> {
        self.put_stream(key, futures::stream::iter([Ok(bytes)])).await
    }

    /// The file, or None when there is none.
    pub async fn get(&self, key: &Key) -> Result<Option<Object>> {
        match self {
            Self::Folder(dir) => read_file(&dir.join(key.as_str())).await,
            Self::Bucket(bucket) => match bucket.client().await.get_object().bucket(&bucket.name).key(key.as_str()).send().await {
                Ok(found) => {
                    let size = found.content_length().and_then(|n| u64::try_from(n).ok()).ok_or_else(|| unavailable("reading a file from S3", "its size is missing"))?;
                    let mut body = found.body;
                    let body = async_stream::stream! {
                        while let Some(chunk) = body.next().await {
                            yield chunk.map_err(std::io::Error::other);
                        }
                    };
                    Ok(Some(Object { size, body: body.boxed() }))
                }
                Err(e) if e.as_service_error().is_some_and(|e| e.is_no_such_key()) => Ok(None),
                Err(e) => Err(s3_error("reading a file from S3", e)),
            },
        }
    }

    /// Whether the file is there, and its size.
    pub async fn size(&self, key: &Key) -> Result<Option<u64>> {
        match self {
            Self::Folder(dir) => match tokio::fs::metadata(dir.join(key.as_str())).await {
                Ok(m) => Ok(Some(m.len())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(unavailable("looking for a file", e)),
            },
            Self::Bucket(bucket) => match bucket.client().await.head_object().bucket(&bucket.name).key(key.as_str()).send().await {
                Ok(found) => Ok(Some(found.content_length().and_then(|n| u64::try_from(n).ok()).unwrap_or(0))),
                Err(e) if e.as_service_error().is_some_and(|e| e.is_not_found()) => Ok(None),
                Err(e) => Err(s3_error("looking for a file in S3", e)),
            },
        }
    }

    /// Copies a file under another name. None when there is nothing to copy.
    pub async fn copy(&self, from: &Key, to: &Key) -> Result<Option<Stored>> {
        let Some(found) = self.get(from).await? else { return Ok(None) };
        let body = found.body.map(|chunk| chunk.map_err(|e| unavailable("reading a stored file", e)));
        Ok(Some(self.put_stream(to, body).await?))
    }

    /// Removes a file. One that is not there is fine.
    pub async fn delete(&self, key: &Key) -> Result<()> {
        match self {
            Self::Folder(dir) => match tokio::fs::remove_file(dir.join(key.as_str())).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(unavailable("removing a file", e)),
                _ => Ok(()),
            },
            Self::Bucket(bucket) => {
                bucket.client().await.delete_object().bucket(&bucket.name).key(key.as_str()).send().await.map_err(|e| s3_error("removing a file from S3", e))?;
                Ok(())
            }
        }
    }
}

async fn read_file(path: &Path) -> Result<Option<Object>> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unavailable("reading a file", e)),
    };
    let size = file.metadata().await.map_err(|e| unavailable("reading a file", e))?.len();
    let body = async_stream::stream! {
        loop {
            let mut chunk = BytesMut::with_capacity(64 * 1024);
            match file.read_buf(&mut chunk).await {
                Ok(0) => break,
                Ok(_) => yield Ok(chunk.freeze()),
                Err(e) => { yield Err(e); break; }
            }
        }
    };
    Ok(Some(Object { size, body: body.boxed() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_ids_name_a_file() {
        assert_eq!(Key::asset("7Yb3kQz9WmTa").unwrap().as_str(), "assets/7Yb3kQz9WmTa");
        assert_eq!(Key::theme_font("7Yb3kQz9WmTa").unwrap().as_str(), "theme-fonts/7Yb3kQz9WmTa");
        for bad in ["", "..", "../x", "a/b", "a.b", "a b", "é"] {
            assert!(Key::asset(bad).is_err(), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn a_folder_keeps_whole_files_only() {
        let dir = std::env::temp_dir().join(format!("present-storage-{}", crate::ids::new_id()));
        let files = Storage::Folder(dir.clone());
        let (a, b) = (Key::asset("one").unwrap(), Key::asset("two").unwrap());
        assert!(files.get(&a).await.unwrap().is_none());
        assert_eq!(files.size(&a).await.unwrap(), None);
        let empty = files.put(&a, Bytes::new()).await.unwrap();
        assert_eq!((empty.size, empty.sha256.as_str()), (0, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
        let chunks = futures::stream::iter([Ok(Bytes::from_static(b"hel")), Ok(Bytes::from_static(b"lo"))]);
        let stored = files.put_stream(&a, chunks).await.unwrap();
        assert_eq!(stored.sha256, hex::encode(Sha256::digest(b"hello")));
        assert_eq!(files.copy(&a, &b).await.unwrap(), Some(stored.clone()));
        assert_eq!(files.get(&b).await.unwrap().unwrap().check().await.unwrap(), stored);
        // Bytes that stop in the middle replace nothing and leave nothing behind.
        let broken = futures::stream::iter([Ok(Bytes::from_static(b"other")), Err(StorageError::Incomplete("gone".into()))]);
        assert!(matches!(files.put_stream(&a, broken).await, Err(StorageError::Incomplete(_))));
        assert_eq!(files.size(&a).await.unwrap(), Some(5));
        assert_eq!(std::fs::read_dir(dir.join("assets")).unwrap().count(), 2);
        files.delete(&a).await.unwrap();
        files.delete(&a).await.unwrap();
        assert!(files.copy(&a, &b).await.unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
