use super::{
    BATCH, ChunkData, Index, KeywordLayout, METADATA_SCHEMA, ReadCache, Refresh, SEEN_SCHEMA,
    chunk_rows, delete_scoped, embed_chunk_vectors, ensure_keyword_schema, new_index,
    offline_layout_key, open, private_file_metadata, semantic_ready, store, store_entry_metadata,
    stored_vector, write_parent, write_projection,
};
use crate::chunk::{self, Chunk};
use crate::documents::{InputManifest, Kind, MatchedChunk, Snapshot, SourceScope};
use crate::fs::lockfile;
use crate::ledger::Guard;
use crate::model::{LocalModel, MODEL, SharedModel};
use crate::profile::{self, Lock, Stage};
use crate::repo::{Repo, hash};
use crate::vectors::{Embedder, Model};
use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::rc::Rc;

struct Baseline {
    connection: Rc<Connection>,
    identity: (u64, u64),
    version: i64,
    semantic: bool,
}

impl Baseline {
    fn check(&self, path: &Path) -> Result<bool> {
        let identity = private_file_metadata(path)?.map(|meta| (meta.dev(), meta.ino()));
        Ok(identity == Some(self.identity) && data_version(&self.connection)? == self.version)
    }
}

fn data_version(connection: &Connection) -> Result<i64> {
    Ok(connection.pragma_query_value(None, "data_version", |row| row.get(0))?)
}

impl Index<'_> {
    pub(crate) fn publish_memory(
        &self,
        id: uuid::Uuid,
        shared: Option<&SharedModel>,
    ) -> Result<()> {
        self.synchronize_journal(Some(id), shared).map(drop)
    }

    pub(crate) fn recover_journal(&self, shared: Option<&SharedModel>) -> Result<Refresh> {
        self.synchronize_journal(None, shared)
    }

    fn synchronize_journal(
        &self,
        id: Option<uuid::Uuid>,
        shared: Option<&SharedModel>,
    ) -> Result<Refresh> {
        let path = self.path();
        for _ in 0..2 {
            let (baseline, manifest) = self.source_baseline(&path, MODEL, false)?;
            if id.is_some() && baseline.is_none() {
                // Capture also works before the first explicit reindex.
                return Ok(Refresh::default());
            }
            let Some(journal) = profile::measure(Stage::SyncPrepare, || {
                Snapshot::read_journal_scope(self.repo, id, manifest)
            })?
            else {
                return Ok(Refresh::default());
            };
            let semantic = baseline.as_ref().map_or_else(
                || crate::model::check_cache(self.repo).is_ok(),
                |baseline| baseline.semantic,
            );
            let snapshot = &journal.snapshot;
            let mut prepared = if !semantic || snapshot.documents.is_empty() {
                Prepared::new(snapshot, baseline.as_ref(), &mut KeywordLayout, !semantic)?
            } else if let Some(model) = shared {
                model.with(self.repo, |model| {
                    Prepared::new(snapshot, baseline.as_ref(), model, false)
                })?
            } else {
                Prepared::new(
                    snapshot,
                    baseline.as_ref(),
                    &mut LocalModel::load(self.repo)?,
                    false,
                )?
            };
            let initial = self.stage_initial(baseline.as_ref(), &mut prepared, snapshot, MODEL)?;
            let guard = Guard::acquire(self.repo, true)?;
            let _lock = self.lock_publication()?;
            if !self.baseline_unchanged(baseline.as_ref(), &path)?
                || !journal.unchanged(self.repo, &guard.ledger)?
            {
                continue;
            }
            if journal.cleanup_pending {
                guard.cleanup_files()?;
            }
            self.apply_publication(initial, &path, &mut prepared, snapshot, MODEL)?;
            return Ok(prepared.report);
        }
        bail!("journal or index changed during preparation; retry journal synchronization")
    }

    fn stage_initial(
        &self,
        baseline: Option<&Baseline>,
        prepared: &mut Prepared,
        snapshot: &Snapshot,
        model: Model,
    ) -> Result<Option<tempfile::NamedTempFile>> {
        if baseline.is_some() {
            return Ok(None);
        }
        self.prepare()?;
        let temporary = tempfile::NamedTempFile::new_in(&self.dir)?;
        let mut connection = new_index(temporary.path())?;
        prepared.apply(&mut connection, self.repo, snapshot, model)?;
        Ok(Some(temporary))
    }

    fn baseline_unchanged(&self, baseline: Option<&Baseline>, path: &Path) -> Result<bool> {
        match baseline {
            Some(baseline) => baseline.check(path),
            None => Ok(private_file_metadata(path)?.is_none()),
        }
    }

    fn apply_publication(
        &self,
        initial: Option<tempfile::NamedTempFile>,
        path: &Path,
        prepared: &mut Prepared,
        snapshot: &Snapshot,
        model: Model,
    ) -> Result<()> {
        if let Some(temporary) = initial {
            self.publish_replacement(temporary, path, false)
        } else {
            prepared.apply(&mut open(path, false)?, self.repo, snapshot, model)
        }
    }

    fn lock_publication(&self) -> Result<Lock> {
        Lock::acquire(
            lockfile(&self.dir.join("index.lock"))?,
            true,
            Stage::IndexLockWait,
            Stage::IndexLockHold,
        )
        .context("lock index for publication")
    }

    pub(crate) fn refresh_sources(
        &self,
        embedder: &mut impl Embedder,
        scope: &SourceScope,
    ) -> Result<Refresh> {
        self.prepare()?;
        let path = self.path();
        for _ in 0..2 {
            let (baseline, manifest) = self.source_baseline(&path, embedder.model(), true)?;
            let scoped = profile::measure(Stage::SyncPrepare, || {
                Snapshot::read_scoped(self.repo, scope, manifest)
            })?;
            if !scoped.has_changes() && baseline.is_some() {
                return Ok(Refresh::default());
            }
            let mut prepared = Prepared::new(&scoped.snapshot, baseline.as_ref(), embedder, false)?;

            let initial = self.stage_initial(
                baseline.as_ref(),
                &mut prepared,
                &scoped.snapshot,
                embedder.model(),
            )?;
            if !scoped.same_paths(self.repo, scope)? {
                continue;
            }
            let _guard = Guard::acquire(self.repo, true)?;
            let _lock = self.lock_publication()?;
            if !self.baseline_unchanged(baseline.as_ref(), &path)?
                || !scoped.sources_unchanged(self.repo, scope)?
            {
                continue;
            }
            self.apply_publication(
                initial,
                &path,
                &mut prepared,
                &scoped.snapshot,
                embedder.model(),
            )?;
            return Ok(prepared.report);
        }
        bail!("sources or index changed during preparation; retry nunc sync")
    }

    fn source_baseline(
        &self,
        path: &Path,
        model: Model,
        require_semantic: bool,
    ) -> Result<(Option<Baseline>, Option<InputManifest>)> {
        let mut cache = ReadCache::default();
        let Some(reader) = self.read_mode(model, require_semantic, true, &mut cache)? else {
            return Ok((None, None));
        };
        let manifest = reader
            .input_manifest()?
            .context("run nunc reindex to populate the source manifest")?;
        let metadata =
            private_file_metadata(path)?.context("index disappeared during preparation")?;
        let baseline = Baseline {
            connection: Rc::clone(&reader.conn),
            identity: (metadata.dev(), metadata.ino()),
            version: data_version(&reader.conn)?,
            semantic: require_semantic || semantic_ready(&reader.conn)?,
        };
        Ok((Some(baseline), Some(manifest)))
    }
}

struct Prepared {
    layout_key: String,
    parents: Vec<Parent>,
    report: Refresh,
    semantic: bool,
}

struct Parent {
    layout: Vec<Chunk>,
    layout_json: String,
    chunks: Vec<(MatchedChunk, Rc<[u8]>)>,
}

impl Prepared {
    fn new(
        snapshot: &Snapshot,
        baseline: Option<&Baseline>,
        embedder: &mut impl Embedder,
        keyword_only: bool,
    ) -> Result<Self> {
        let mut settings = snapshot.chunking.clone();
        let layout_key = if keyword_only {
            settings.strategy = chunk::Strategy::Structural;
            offline_layout_key(&snapshot.chunking)?
        } else {
            hash(&serde_json::to_vec(&snapshot.chunking)?)
        };
        let mut report = Refresh::default();
        let mut parents = Vec::new();
        let mut vectors = HashMap::<String, Rc<[u8]>>::new();
        for parent in &snapshot.documents {
            let layout = profile::measure(Stage::SyncChunk, || {
                chunk::layout(&parent.text, parent.markdown, &settings, embedder)
            })
            .with_context(|| format!("chunk {}", parent.provenance.path))?;
            let rows = chunk_rows(parent, &layout)?;
            for batch in rows.chunks(BATCH) {
                let mut pending = Vec::new();
                let mut new_hashes = HashSet::new();
                for row in batch {
                    let digest = &row.provenance.content_hash;
                    if vectors.contains_key(digest) || !new_hashes.insert(digest) {
                        continue;
                    }
                    if let Some(baseline) = baseline
                        && let Some(vector) = stored_vector(&baseline.connection, digest)?
                    {
                        vectors.insert(digest.clone(), Rc::from(vector));
                        continue;
                    }
                    if keyword_only {
                        vectors.insert(digest.clone(), Rc::from([]));
                    } else {
                        pending.push((digest, row.text));
                    }
                }
                if !pending.is_empty() {
                    let passages: Vec<_> = pending.iter().map(|(_, text)| *text).collect();
                    let encoded = embed_chunk_vectors(embedder, &passages)
                        .with_context(|| format!("embed {}", parent.provenance.path))?;
                    report.embedded += encoded.len();
                    for ((digest, _), vector) in pending.into_iter().zip(encoded) {
                        vectors.insert(digest.clone(), Rc::from(vector));
                    }
                }
            }
            report.documents += rows.len();
            let chunks = rows
                .into_iter()
                .map(|row| {
                    let vector = vectors
                        .get(&row.provenance.content_hash)
                        .context("missing prepared vector")?;
                    report.skipped += usize::from(vector.is_empty());
                    Ok((row.provenance, Rc::clone(vector)))
                })
                .collect::<Result<_>>()?;
            parents.push(Parent {
                layout_json: serde_json::to_string(&layout)?,
                layout,
                chunks,
            });
        }
        report.reused = report.documents - report.embedded - report.skipped;
        Ok(Self {
            layout_key,
            parents,
            report,
            semantic: !keyword_only,
        })
    }

    fn apply(
        &mut self,
        connection: &mut Connection,
        repo: &Repo,
        snapshot: &Snapshot,
        model: Model,
    ) -> Result<()> {
        let tx = connection.transaction()?;
        ensure_keyword_schema(&tx)?;
        tx.execute_batch(METADATA_SCHEMA)?;
        tx.execute_batch(SEEN_SCHEMA)?;
        for (parent, staged) in snapshot.documents.iter().zip(&self.parents) {
            tx.execute(
                "INSERT INTO seen_parents VALUES (?1)",
                [&parent.provenance.id],
            )?;
            let origin =
                serde_json::to_string(&(&parent.provenance.entry_kind, &parent.provenance.git))?;
            write_parent(&tx, parent, &self.layout_key, &staged.layout_json, &origin)?;
            if parent.provenance.kind == Kind::Memory {
                store_entry_metadata(&tx, &parent.provenance.id, &parent.provenance.metadata)?;
            }
            for (chunk, (provenance, vector)) in staged.layout.iter().zip(&staged.chunks) {
                let text = parent
                    .text
                    .get(chunk.span.clone())
                    .context("invalid prepared chunk span")?;
                let row = ChunkData {
                    provenance: provenance.clone(),
                    text,
                    chunk,
                };
                tx.execute("INSERT INTO seen VALUES (?1)", [&row.provenance.id])?;
                store(&tx, parent, &row, vector)?;
            }
        }
        let affected = snapshot
            .affected_parents
            .as_ref()
            .context("missing scoped parent set")?;
        self.report.deleted = delete_scoped(&tx, affected)?;
        write_projection(&tx, snapshot, repo, model, self.semantic)?;
        profile::measure(Stage::SyncCommit, || tx.commit())?;
        Ok(())
    }
}
