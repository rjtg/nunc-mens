use crate::documents::{Snapshot, SourceStamp, source_id};
use anyhow::Result;
use chrono::{SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Transaction, params};

use super::Reader;

pub(crate) struct IndexedObservation {
    pub stamp: Option<SourceStamp>,
    pub indexed_at: String,
}

pub(super) fn store(tx: &Transaction<'_>, snapshot: &Snapshot) -> Result<()> {
    if snapshot
        .observed_sources
        .as_ref()
        .is_some_and(Vec::is_empty)
    {
        return Ok(());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS source_observations (
            parent_id TEXT PRIMARY KEY NOT NULL,
            revision TEXT NOT NULL,
            stamp TEXT,
            indexed_at TEXT NOT NULL
        ) STRICT, WITHOUT ROWID;",
    )?;
    let upsert = "INSERT INTO source_observations VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT(parent_id) DO UPDATE SET
            revision=excluded.revision, stamp=excluded.stamp,
            indexed_at=CASE WHEN revision=excluded.revision THEN indexed_at ELSE excluded.indexed_at END
        WHERE revision!=excluded.revision OR stamp IS NOT excluded.stamp";
    let mut store = tx.prepare(upsert)?;
    let mut remove = tx.prepare("DELETE FROM source_observations WHERE parent_id=?1")?;
    let indexed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let manifest = &snapshot.input_manifest;
    let mut update = |path| -> Result<()> {
        let parent = source_id(path)?;
        if let Some((revision, stamp)) = manifest.source_revision(path) {
            let stamp = stamp.map(serde_json::to_string).transpose()?;
            store.execute(params![parent, revision, stamp, indexed_at])?;
        } else {
            remove.execute([parent])?;
        }
        Ok(())
    };
    if let Some(paths) = &snapshot.observed_sources {
        for path in paths {
            update(path)?;
        }
    } else {
        for path in manifest.source_paths() {
            update(path)?;
        }
        tx.execute(
            "DELETE FROM source_observations
             WHERE NOT EXISTS (SELECT 1 FROM parents WHERE parents.id=source_observations.parent_id)",
            [],
        )?;
    }
    Ok(())
}

impl Reader {
    pub(crate) fn has_source_observations(&self) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='source_observations')",
            [],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn source_observation(&self, parent_id: &str) -> Result<Option<IndexedObservation>> {
        let row: Option<(Option<String>, String)> = self
            .conn
            .prepare_cached("SELECT stamp, indexed_at FROM source_observations WHERE parent_id=?1")?
            .query_row([parent_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        row.map(|(stamp, indexed_at)| {
            Ok(IndexedObservation {
                stamp: stamp.as_deref().map(serde_json::from_str).transpose()?,
                indexed_at,
            })
        })
        .transpose()
    }
}
