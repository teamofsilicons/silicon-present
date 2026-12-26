//! `present-service move-data`: copies the uploaded files of a service that kept them in a folder to the bucket, and
//! then proves that nothing is missing or different.
//!
//! The database says which files there are, how large they are and what their SHA-256 is. The folder is only read, the
//! database too, and a file that is already in the bucket is never written again, so the command can run any number of
//! times, also while the old service still runs. Run it a last time once that service has stopped.

use std::path::Path;

use anyhow::{Context, bail};
use futures::StreamExt;

use crate::config::MoveData;
use crate::storage::{Bucket, Key, Storage, Stored};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files in the bucket that are exactly what the database says.
    pub files: u64,
    pub bytes: u64,
    /// How many of them this run copied.
    pub copied: u64,
    /// Files in the folder that no row mentions. They stay where they are.
    pub not_mentioned: u64,
}

/// A table of files: its name, the folder inside PRESENT_DATA_DIR, and how its files are named in storage.
type Kind = (&'static str, &'static str, fn(&str) -> crate::storage::Result<Key>);
const KINDS: [Kind; 2] = [("assets", "assets", Key::asset), ("theme_fonts", "theme-fonts", Key::theme_font)];

pub async fn run(settings: MoveData) -> anyhow::Result<()> {
    let pool = crate::connect(&settings.database_url, 2).await?;
    let to = Storage::Bucket(Bucket::new(settings.bucket, settings.endpoint));
    let report = move_data(&pool, &settings.from, &to).await?;
    tracing::info!(
        files = report.files,
        bytes = report.bytes,
        copied = report.copied,
        not_mentioned = report.not_mentioned,
        "every file the database knows is in the bucket, with the same size and SHA-256"
    );
    pool.close().await;
    Ok(())
}

pub async fn move_data(pool: &sqlx::PgPool, from: &Path, to: &Storage) -> anyhow::Result<Report> {
    if !from.is_dir() {
        bail!("PRESENT_DATA_DIR `{}` is not a folder that can be read; nothing was copied", from.display());
    }
    let old = Storage::Folder(from.to_path_buf());
    let mut report = Report::default();
    let mut all = Vec::new();
    for (table, folder, key) in KINDS {
        let rows: Vec<(String, i64, String)> = {
            // Not even by mistake can this change a row.
            let mut tx = pool.begin().await?;
            sqlx::query("set transaction read only").execute(&mut *tx).await?;
            sqlx::query_as(sql!("select id, size, sha256 from {table} order by id")).fetch_all(&mut *tx).await.with_context(|| format!("reading the table {table}"))?
        };
        let mut known = std::collections::HashSet::new();
        for (id, size, sha256) in rows {
            let key = key(&id).with_context(|| format!("{table}: `{id}`"))?;
            let row = Stored { size: u64::try_from(size)?, sha256 };
            report.copied += u64::from(copy(&old, to, &key, &row).await.with_context(|| format!("copying {}", key.as_str()))?);
            known.insert(id);
            all.push((key, row));
        }
        report.not_mentioned += others(&from.join(folder), &known)?;
    }
    // Only what can be read back from the bucket counts, whichever run put it there.
    for (key, row) in &all {
        let name = key.as_str();
        let Some(found) = to.get(key).await? else {
            match old.size(key).await? {
                None => bail!("{name}: the database knows this file, but neither the folder nor the bucket has it"),
                Some(_) => bail!("{name}: the file in the folder is not the one the database describes ({} bytes, SHA-256 {}), so it was not copied", row.size, row.sha256),
            }
        };
        let found = found.check().await.with_context(|| format!("reading {name} back"))?;
        if found != *row {
            bail!("{name}: the bucket has {} bytes with SHA-256 {}, the database says {} bytes with SHA-256 {}", found.size, found.sha256, row.size, row.sha256);
        }
        report.files += 1;
        report.bytes += found.size;
    }
    if report.files != all.len() as u64 {
        bail!("the bucket has {} of {} files", report.files, all.len());
    }
    Ok(report)
}

/// Copies one file unless the bucket has one of that name. A file that is missing or not what the row says is not copied;
/// the comparison afterwards names it. So one bad file doesn't keep the good ones from being copied.
async fn copy(old: &Storage, to: &Storage, key: &Key, row: &Stored) -> anyhow::Result<bool> {
    if to.size(key).await?.is_some() {
        return Ok(false);
    }
    let Some(found) = old.get(key).await? else { return Ok(false) };
    if found.check().await? != *row {
        return Ok(false);
    }
    let Some(found) = old.get(key).await? else { return Ok(false) };
    let body = found.body.map(|chunk| chunk.map_err(|e| crate::storage::StorageError::Incomplete(e.to_string())));
    to.put_stream(key, body).await?;
    Ok(true)
}

/// How many files of the folder are not among the known ones.
fn others(folder: &Path, known: &std::collections::HashSet<String>) -> anyhow::Result<u64> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e).with_context(|| format!("reading {}", folder.display())),
    };
    let mut count = 0;
    for entry in entries {
        count += u64::from(!entry?.file_name().to_str().is_some_and(|name| known.contains(name)));
    }
    Ok(count)
}
