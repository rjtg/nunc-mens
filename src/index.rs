use crate::chunk::{self, Chunk, Strategy};
use crate::documents::{
    Document, InputManifest, Kind, MatchedChunk, Provenance, Snapshot, SourceChanges, SourceScope,
};
use crate::entries::{Commit, EntryKind, UserMetadata};
use crate::fs::{effective_uid, lockfile, private_dir, sync_dir};
use crate::ledger::Guard;
use crate::profile::{self, Lock, Stage};
use crate::reindex_progress::{self, Phase, Progress};
use crate::repo::{Repo, hash};
use crate::vectors::{self, Embedder, Model};
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, params, params_from_iter,
};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[path = "index_health.rs"]
pub(crate) mod health;
#[path = "index_source.rs"]
mod source;
#[path = "index_source_observations.rs"]
mod source_observations;
pub(crate) use source_observations::IndexedObservation;

const INDEX_NAME: &str = "index.sqlite3";
const VERSION: u32 = 2;
const SEEN_SCHEMA: &str = "
    CREATE TEMP TABLE seen (id TEXT PRIMARY KEY) WITHOUT ROWID;
    CREATE TEMP TABLE seen_parents (id TEXT PRIMARY KEY) WITHOUT ROWID;
";
const KEYWORD_SCHEMA: &str = "
    CREATE TABLE retrieval_state (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        semantic_ready INTEGER NOT NULL CHECK (semantic_ready IN (0, 1))
    ) STRICT;
    INSERT INTO retrieval_state SELECT 1, EXISTS(SELECT 1 FROM metadata);
    CREATE VIRTUAL TABLE chunk_terms USING fts5(text, content='documents', content_rowid='rowid');
    CREATE TRIGGER chunk_terms_insert AFTER INSERT ON documents BEGIN
        INSERT INTO chunk_terms(rowid, text) VALUES (new.rowid, new.text);
    END;
    CREATE TRIGGER chunk_terms_delete AFTER DELETE ON documents BEGIN
        INSERT INTO chunk_terms(chunk_terms, rowid, text) VALUES ('delete', old.rowid, old.text);
    END;
    CREATE TRIGGER chunk_terms_update AFTER UPDATE OF text ON documents WHEN new.text != old.text BEGIN
        INSERT INTO chunk_terms(chunk_terms, rowid, text) VALUES ('delete', old.rowid, old.text);
        INSERT INTO chunk_terms(rowid, text) VALUES (new.rowid, new.text);
    END;
    INSERT INTO chunk_terms(chunk_terms) VALUES ('rebuild');
";
// The same scoped row IDs constrain both cosine and lexical retrieval.
const SCOPED_ROWS: &str = "
    SELECT d.rowid FROM json_each(?1) AS scope
    JOIN documents AS d ON d.path=json_extract(scope.value,'$[0]')
    UNION ALL
    SELECT d.rowid FROM json_each(?1) AS scope
    JOIN documents AS d ON d.path>=json_extract(scope.value,'$[0]') || '/'
        AND d.path<json_extract(scope.value,'$[1]')
";
const BATCH: usize = 16;
const METADATA_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS entry_metadata (
        parent_id TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY(parent_id,key)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS entry_metadata_values ON entry_metadata(key,value,parent_id);
    CREATE TRIGGER IF NOT EXISTS delete_entry_metadata AFTER DELETE ON parents BEGIN
        DELETE FROM entry_metadata WHERE parent_id=old.id;
    END;
";

fn metadata_predicate(binding: &str) -> String {
    format!(
        "parent_id IN (
            SELECT metadata.parent_id FROM json_each({binding}) AS filter
            JOIN entry_metadata AS metadata ON metadata.key=filter.key AND metadata.value=filter.value
            GROUP BY metadata.parent_id
            HAVING count(*) = (SELECT count(*) FROM json_each({binding}))
        )"
    )
}
const SCHEMA: &str = "
    CREATE TABLE metadata (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        repo_id TEXT NOT NULL,
        model_id TEXT NOT NULL,
        model_revision TEXT NOT NULL,
        dimensions INTEGER NOT NULL CHECK (dimensions > 0),
        digest TEXT NOT NULL,
        chunking TEXT NOT NULL
    ) STRICT;
    CREATE TABLE parents (
        id TEXT PRIMARY KEY,
        text TEXT NOT NULL,
        revision TEXT NOT NULL,
        layout_key TEXT NOT NULL,
        layout TEXT NOT NULL,
        origin TEXT NOT NULL
    ) STRICT;
    CREATE TABLE documents (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL CHECK (kind IN ('memory', 'source')),
        path TEXT NOT NULL,
        timestamp TEXT,
        line_start INTEGER NOT NULL,
        line_end INTEGER NOT NULL,
        text TEXT NOT NULL,
        hash TEXT NOT NULL,
        vector BLOB NOT NULL,
        parent_id TEXT NOT NULL,
        chunk TEXT NOT NULL,
        section_start INTEGER NOT NULL,
        section_end INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX chunk_hash ON documents(hash);
    CREATE INDEX chunk_parent ON documents(parent_id);
";

pub(crate) struct Index<'a> {
    repo: &'a Repo,
    dir: PathBuf,
}

pub(crate) struct PooledPassages {
    pub vector: Vec<f32>,
    pub count: usize,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Refresh {
    pub documents: usize,
    pub embedded: usize,
    pub deleted: usize,
    pub reused: usize,
    pub unchanged: usize,
    pub skipped: usize,
}

#[derive(Default)]
pub(crate) struct ReadCache(Option<(PathBuf, u64, u64, Rc<Connection>)>);

pub(crate) struct Reader {
    conn: Rc<Connection>,
    _lock: Lock,
    pub digest: String,
    pub strategy: Strategy,
    dimensions: usize,
    has_entry_metadata: bool,
}

pub(crate) fn publish_captured(
    repo: &Repo,
    id: uuid::Uuid,
    model: Option<&crate::model::SharedModel>,
) {
    if let Err(error) = Index::for_repo(repo).and_then(|index| index.publish_memory(id, model)) {
        eprintln!("nunc: memory {id} was saved; indexing pending: {error:#}");
    }
}

impl<'a> Index<'a> {
    #[cfg(test)]
    pub(crate) fn for_test(repo: &'a Repo, dir: PathBuf) -> Self {
        Self { repo, dir }
    }

    pub(crate) fn for_repo(repo: &'a Repo) -> Result<Self> {
        Ok(Self {
            repo,
            dir: repo.state()?,
        })
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.dir.join(INDEX_NAME)
    }

    fn prepare(&self) -> Result<()> {
        fs::create_dir_all(self.dir.parent().context("missing index state parent")?)?;
        private_dir(&self.dir)
    }

    pub(crate) fn refresh(&self, embedder: &mut impl Embedder, full: bool) -> Result<Refresh> {
        self.refresh_with_progress(embedder, full, None)
    }

    pub(crate) fn refresh_with_progress(
        &self,
        embedder: &mut impl Embedder,
        full: bool,
        progress: Option<&Progress>,
    ) -> Result<Refresh> {
        self.refresh_mode(embedder, full, false, progress)
    }

    pub(crate) fn refresh_keyword(
        &self,
        full: bool,
        progress: Option<&Progress>,
    ) -> Result<Refresh> {
        self.refresh_mode(&mut KeywordLayout, full, true, progress)
    }

    #[cfg(test)]
    pub(crate) fn refresh_scoped(
        &self,
        embedder: &mut impl Embedder,
        scope: &Path,
    ) -> Result<Refresh> {
        self.refresh_sources(embedder, &SourceScope::Tree(scope.to_path_buf()))
    }

    pub(crate) fn source_watch_changes(
        &self,
        model: Model,
        scope: &SourceScope,
        cache: &mut ReadCache,
    ) -> Result<Option<SourceChanges>> {
        let config = scope.config(self.repo)?;
        let Some(reader) = self.read_mode(model, false, false, cache)? else {
            return Ok(None);
        };
        if !reader.has_entry_metadata
            || !has_keyword_schema(&reader.conn)?
            || (!config.sources.is_empty() && !semantic_ready(&reader.conn)?)
        {
            return Ok(None);
        }
        let manifest = reader.input_manifest()?;
        drop(reader);
        match manifest {
            Some(manifest) => manifest.source_changes(self.repo, scope),
            None => Ok(None),
        }
    }

    #[cfg(test)]
    fn scoped_watch_is_current(
        &self,
        model: Model,
        scope: &Path,
        cache: &mut ReadCache,
    ) -> Result<bool> {
        Ok(self
            .source_watch_changes(model, &SourceScope::Tree(scope.to_path_buf()), cache)?
            .is_some_and(|changes| changes.files == 0))
    }

    fn refresh_mode(
        &self,
        embedder: &mut impl Embedder,
        full: bool,
        keyword_only: bool,
        progress: Option<&Progress>,
    ) -> Result<Refresh> {
        let guard = Guard::acquire(self.repo, true)?;
        guard.cleanup_files()?;
        self.prepare()?;
        let _lock = Lock::acquire(
            lockfile(&self.dir.join("index.lock"))?,
            true,
            Stage::IndexLockWait,
            Stage::IndexLockHold,
        )
        .context("lock index for refresh")?;
        let path = self.path();
        let existing = existing_private_file(&path)?;
        let model = embedder.model();
        let mut update = || -> Result<Refresh> {
            if full || !existing {
                let snapshot = profile::measure(Stage::SyncPrepare, || {
                    Snapshot::read_with_progress(self.repo, progress)
                })?;
                self.rebuild(&path, snapshot, embedder, existing, keyword_only, progress)
            } else {
                let mut connection = open(&path, false)?;
                let version: u32 =
                    connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
                if version == 1 {
                    drop(connection);
                    let snapshot = profile::measure(Stage::SyncPrepare, || {
                        Snapshot::read_with_progress(self.repo, progress)
                    })?;
                    return self.rebuild(
                        &path,
                        snapshot,
                        embedder,
                        existing,
                        keyword_only,
                        progress,
                    );
                }
                let digest = check(&connection, self.repo, model)?;
                let snapshot = profile::measure(Stage::SyncPrepare, || {
                    Snapshot::read_with_progress(self.repo, progress)
                })?;
                if digest == snapshot.digest && (keyword_only || semantic_ready(&connection)?) {
                    reindex_progress::step(progress, Phase::Saving)?;
                    let tx = connection.transaction()?;
                    ensure_keyword_schema(&tx)?;
                    tx.execute_batch(METADATA_SCHEMA)?;
                    store_search_metadata(&tx, &snapshot)?;
                    reindex_progress::step(progress, Phase::Saving)?;
                    profile::measure(Stage::SyncCommit, || tx.commit())?;
                    let documents =
                        connection
                            .query_row("SELECT count(*) FROM documents", [], |row| row.get(0))?;
                    return Ok(Refresh {
                        documents,
                        unchanged: documents,
                        ..Refresh::default()
                    });
                }
                update_rows(
                    &mut connection,
                    snapshot,
                    embedder,
                    self.repo,
                    keyword_only,
                    progress,
                )
            }
        };
        update().with_context(|| {
            if full {
                format!("rebuild SQLite index {}", path.display())
            } else {
                format!("refresh SQLite index {}; use nunc reindex --full to recover a damaged or incompatible index", path.display())
            }
        })
    }

    fn rebuild(
        &self,
        path: &Path,
        snapshot: Snapshot,
        embedder: &mut impl Embedder,
        existing: bool,
        keyword_only: bool,
        progress: Option<&Progress>,
    ) -> Result<Refresh> {
        let temporary = tempfile::NamedTempFile::new_in(&self.dir)?;
        let report = {
            let mut connection = new_index(temporary.path())?;
            update_rows(
                &mut connection,
                snapshot,
                embedder,
                self.repo,
                keyword_only,
                progress,
            )?
        };
        reindex_progress::step(progress, Phase::Saving)?;
        self.publish_replacement(temporary, path, existing)?;
        Ok(report)
    }

    fn publish_replacement(
        &self,
        temporary: tempfile::NamedTempFile,
        path: &Path,
        existing: bool,
    ) -> Result<()> {
        temporary.as_file().sync_all()?;
        // A crashed rollback journal belongs to the old inode and must be recovered
        // before publishing a new inode at that name.
        let journal = self.dir.join(format!("{INDEX_NAME}-journal"));
        if existing_private_file(&journal)? {
            if existing {
                let connection = open(path, false)?;
                connection
                    .pragma_query_value(None, "schema_version", |_| Ok(()))
                    .context("recover the old rollback journal; move the old index and journal aside if they are damaged")?;
            }
            if existing_private_file(&journal)? {
                fs::remove_file(&journal).context("remove the inactive SQLite rollback journal")?;
            }
        }
        temporary.persist(path)?;
        sync_dir(&self.dir)?;
        Ok(())
    }

    pub(crate) fn purge(&self, ids: impl Iterator<Item = uuid::Uuid>) -> Result<()> {
        let path = self.path();
        if !existing_private_file(&path)? {
            return Ok(());
        }
        private_dir(&self.dir)?;
        let lock = lockfile(&self.dir.join("index.lock"))?;
        lock.lock()?;
        let mut conn = open(&path, false)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        ensure!(
            version == 1 || version == VERSION,
            "incompatible index; run nunc reindex --full"
        );
        let tx = conn.transaction()?;
        let mut erased = 0;
        let mut purged = Vec::new();
        for id in ids {
            let key = id.to_string();
            if version == 1 {
                erased += tx.execute("DELETE FROM documents WHERE id=?1", [&key])?;
            } else {
                let removed = tx.execute("DELETE FROM documents WHERE parent_id=?1", [&key])?
                    + tx.execute("DELETE FROM parents WHERE id=?1", [&key])?;
                erased += removed;
                if removed != 0 {
                    purged.push(id);
                }
            }
        }
        if erased != 0 {
            let mut digest = String::new();
            if version == VERSION {
                let previous: String =
                    tx.query_row("SELECT digest FROM metadata WHERE singleton=1", [], |row| {
                        row.get(0)
                    })?;
                // A damaged disposable manifest must not prevent erasing rows.
                if let Ok(Some(mut manifest)) = input_manifest(&tx, &previous) {
                    for id in purged {
                        manifest.remove_memory(id);
                    }
                    digest = manifest.projection_digest()?;
                    write_input_manifest(&tx, &digest, None, &manifest)?;
                }
            }
            tx.execute("UPDATE metadata SET digest=?1", [&digest])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn read(&self, model: Model) -> Result<Option<Reader>> {
        self.read_mode(model, true, false, &mut ReadCache::default())
    }

    #[cfg(test)]
    pub(crate) fn read_keyword(&self, model: Model) -> Result<Option<Reader>> {
        self.read_mode(model, false, true, &mut ReadCache::default())
    }

    pub(crate) fn read_mode(
        &self,
        model: Model,
        semantic: bool,
        keyword: bool,
        cache: &mut ReadCache,
    ) -> Result<Option<Reader>> {
        let path = self.path();
        if !existing_private_file(&path)? {
            cache.0 = None;
            return Ok(None);
        }
        private_dir(&self.dir)?;
        let lock = Lock::acquire(
            lockfile(&self.dir.join("index.lock"))?,
            false,
            Stage::IndexLockWait,
            Stage::IndexLockHold,
        )
        .context("lock index for reading")?;
        let open_reader = || -> Result<Option<Reader>> {
            let Some(meta) = private_file_metadata(&path)? else {
                cache.0 = None;
                return Ok(None);
            };
            let conn = match &cache.0 {
                Some((cached_path, dev, ino, conn))
                    if *cached_path == path && *dev == meta.dev() && *ino == meta.ino() =>
                {
                    Rc::clone(conn)
                }
                _ => {
                    cache.0 = None;
                    let conn = Rc::new(open(&path, true)?);
                    cache.0 = Some((path.clone(), meta.dev(), meta.ino(), Rc::clone(&conn)));
                    conn
                }
            };
            let digest = check(&conn, self.repo, model)?;
            if keyword {
                ensure!(
                    has_keyword_schema(&conn)?,
                    "keyword index is absent; run nunc reindex --keyword-only"
                );
            }
            if semantic {
                ensure!(
                    semantic_ready(&conn)?,
                    "semantic embeddings are pending; run nunc reindex with the model"
                );
            }
            let chunking: String =
                conn.query_row("SELECT chunking FROM metadata", [], |row| row.get(0))?;
            let strategy = serde_json::from_str(&chunking)?;
            let has_entry_metadata = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='entry_metadata')",
                [],
                |row| row.get(0),
            )?;
            Ok(Some(Reader {
                conn,
                _lock: lock,
                digest,
                strategy,
                dimensions: model.dimensions,
                has_entry_metadata,
            }))
        };
        open_reader().with_context(|| {
            format!(
                "read index {}; use nunc reindex --full to recover a damaged or incompatible index",
                path.display()
            )
        })
    }
}

fn store_search_metadata(tx: &Transaction<'_>, snapshot: &Snapshot) -> Result<()> {
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS chunk_path ON documents(path);
        CREATE TABLE IF NOT EXISTS snapshot_inputs (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
            digest TEXT NOT NULL,
            stamps TEXT,
            manifest TEXT NOT NULL
        ) STRICT;
        DROP TABLE IF EXISTS snapshot_freshness;
        DROP TABLE IF EXISTS snapshot_source_manifest;",
    )?;
    source_observations::store(tx, snapshot)?;
    write_input_manifest(
        tx,
        &snapshot.digest,
        snapshot.freshness.as_deref(),
        &snapshot.input_manifest,
    )
}

fn write_input_manifest(
    tx: &Transaction<'_>,
    digest: &str,
    stamps: Option<&str>,
    manifest: &InputManifest,
) -> Result<()> {
    tx.execute(
        "INSERT INTO snapshot_inputs VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(singleton) DO UPDATE SET digest=excluded.digest, stamps=excluded.stamps,
                                            manifest=excluded.manifest
         WHERE digest != excluded.digest OR stamps IS NOT excluded.stamps OR manifest != excluded.manifest",
        params![digest, stamps, serde_json::to_string(manifest)?],
    )?;
    Ok(())
}

fn has_keyword_schema(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='retrieval_state')",
        [],
        |row| row.get(0),
    )?)
}

fn ensure_keyword_schema(tx: &Transaction<'_>) -> Result<()> {
    if !has_keyword_schema(tx)? {
        tx.execute_batch(KEYWORD_SCHEMA)?;
    }
    Ok(())
}

fn semantic_ready(conn: &Connection) -> Result<bool> {
    if has_keyword_schema(conn)? {
        Ok(conn.query_row(
            "SELECT semantic_ready FROM retrieval_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )?)
    } else {
        Ok(true)
    }
}

fn offline_layout_key(settings: &chunk::Settings) -> Result<String> {
    Ok(hash(&serde_json::to_vec(&("keyword-byte-v1", settings))?))
}

struct KeywordLayout;

impl Embedder for KeywordLayout {
    fn model(&self) -> Model {
        crate::model::MODEL
    }

    fn passages(&mut self, _: &[&str]) -> Result<Vec<Vec<f32>>> {
        anyhow::bail!("keyword layout does not perform inference")
    }

    fn token_offsets(&self, text: &str) -> Result<Vec<(usize, usize)>> {
        Ok(chunk::offline_token_offsets(text).collect())
    }
}

fn existing_private_file(path: &Path) -> Result<bool> {
    Ok(private_file_metadata(path)?.is_some())
}

fn private_file_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_file()
                    && meta.uid() == effective_uid()
                    && meta.mode() & 0o077 == 0
                    && meta.nlink() == 1,
                "index artifact must be a private regular file: {}",
                path.display()
            );
            Ok(Some(meta))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

fn open(path: &Path, read_only: bool) -> Result<Connection> {
    let mode = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    Ok(Connection::open_with_flags(
        path,
        mode | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

fn new_index(path: &Path) -> Result<Connection> {
    let mut connection = open(path, false)?;
    let transaction = connection.transaction()?;
    transaction.execute_batch(SCHEMA)?;
    transaction.pragma_update(None, "user_version", VERSION)?;
    profile::measure(Stage::SyncCommit, || transaction.commit())?;
    Ok(connection)
}

fn check(conn: &Connection, repo: &Repo, model: Model) -> Result<String> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(
        version == VERSION,
        "SQLite schema {version} is incompatible with schema {VERSION}"
    );
    let (repo_id, id, revision, dims, digest): (String, String, String, usize, String) = conn.query_row(
        "SELECT repo_id, model_id, model_revision, dimensions, digest FROM metadata WHERE singleton = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )?;
    ensure!(
        repo_id == repo.id,
        "index belongs to a different repository"
    );
    ensure!(
        (id.as_str(), revision.as_str(), dims) == (model.id, model.revision, model.dimensions),
        "index embedding model or dimensions are incompatible"
    );
    Ok(digest)
}

fn input_manifest(conn: &Connection, digest: &str) -> Result<Option<InputManifest>> {
    if !has_input_metadata(conn)? {
        return Ok(None);
    }
    let manifest: Option<String> = conn
        .query_row(
            "SELECT manifest FROM snapshot_inputs WHERE singleton=1 AND digest=?1",
            [digest],
            |row| row.get(0),
        )
        .optional()?;
    manifest
        .map(|data| serde_json::from_str(&data).context("decode input manifest"))
        .transpose()
}

fn has_input_metadata(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='snapshot_inputs')",
        [],
        |row| row.get(0),
    )?)
}

fn update_rows(
    conn: &mut Connection,
    snapshot: Snapshot,
    embedder: &mut impl Embedder,
    repo: &Repo,
    keyword_only: bool,
    progress: Option<&Progress>,
) -> Result<Refresh> {
    let model = embedder.model();
    let transaction = conn.transaction()?;
    ensure_keyword_schema(&transaction)?;
    transaction.execute_batch(METADATA_SCHEMA)?;
    let mut complete = !keyword_only || semantic_ready(&transaction)?;
    transaction.execute_batch(SEEN_SCHEMA)?;
    let mut report = Refresh::default();
    let layout_key = hash(&serde_json::to_vec(&snapshot.chunking)?);
    let offline_key = offline_layout_key(&snapshot.chunking)?;
    let acceptable_fallback = if keyword_only {
        &offline_key
    } else {
        &layout_key
    };
    let total = snapshot.documents.len();
    for (done, parent) in snapshot.documents.iter().enumerate() {
        reindex_progress::step(progress, Phase::Chunking(done, total))?;
        let id = &parent.provenance.id;
        transaction.execute("INSERT INTO seen_parents VALUES (?1)", [id])?;
        let origin =
            serde_json::to_string(&(&parent.provenance.entry_kind, &parent.provenance.git))?;
        let known: Option<(String, String)> = transaction
            .query_row(
                "SELECT layout, layout_key FROM parents WHERE id=?1 AND revision=?2 AND layout_key IN (?3,?4)",
                params![id, parent.hash, layout_key, acceptable_fallback],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let layout: Vec<Chunk> = match known {
            Some((json, key)) => {
                complete &= key == layout_key;
                transaction.execute(
                    "UPDATE parents SET origin=?2 WHERE id=?1 AND origin!=?2",
                    params![id, origin],
                )?;
                serde_json::from_str(&json)?
            }
            None => {
                let mut settings = snapshot.chunking.clone();
                let key = if keyword_only {
                    complete = false;
                    settings.strategy = Strategy::Structural;
                    &offline_key
                } else {
                    &layout_key
                };
                let layout = profile::measure(Stage::SyncChunk, || {
                    chunk::layout(&parent.text, parent.markdown, &settings, embedder)
                })
                .with_context(|| format!("chunk {}", parent.provenance.path))?;
                write_parent(
                    &transaction,
                    parent,
                    key,
                    &serde_json::to_string(&layout)?,
                    &origin,
                )?;
                layout
            }
        };
        if parent.provenance.kind == Kind::Memory {
            store_entry_metadata(&transaction, id, &parent.provenance.metadata)?;
        }
        report.documents += layout.len();
        let mut changed = Vec::new();
        for data in chunk_rows(parent, &layout)? {
            transaction.execute("INSERT INTO seen VALUES (?1)", [&data.provenance.id])?;
            let existing = stored_vector(&transaction, &data.provenance.content_hash)?;
            if let Some(vector) = existing {
                report.reused += 1;
                store(&transaction, parent, &data, &vector)?;
            } else if keyword_only {
                complete = false;
                report.skipped += 1;
                store(&transaction, parent, &data, &[])?;
            } else {
                changed.push(data);
                if changed.len() == BATCH {
                    reindex_progress::step(
                        progress,
                        Phase::Embedding(report.embedded, changed.len()),
                    )?;
                    report.embedded += store_batch(&transaction, embedder, parent, &changed)?;
                    reindex_progress::step(progress, Phase::Chunking(done, total))?;
                    changed.clear();
                }
            }
        }
        if !changed.is_empty() {
            reindex_progress::step(progress, Phase::Embedding(report.embedded, changed.len()))?;
            report.embedded += store_batch(&transaction, embedder, parent, &changed)?;
        }
    }
    reindex_progress::step(progress, Phase::Saving)?;
    if let Some(affected) = &snapshot.affected_parents {
        report.deleted = delete_scoped(&transaction, affected)?;
    } else {
        report.deleted = transaction.execute(
            "DELETE FROM documents WHERE id NOT IN (SELECT id FROM seen)",
            [],
        )?;
        transaction.execute(
            "DELETE FROM parents WHERE id NOT IN (SELECT id FROM seen_parents)",
            [],
        )?;
    }
    write_projection(&transaction, &snapshot, repo, model, complete)?;
    reindex_progress::step(progress, Phase::Saving)?;
    profile::measure(Stage::SyncCommit, || transaction.commit())?;
    Ok(report)
}

fn write_parent(
    tx: &Transaction<'_>,
    parent: &Document,
    key: &str,
    layout: &str,
    origin: &str,
) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO parents VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            parent.provenance.id,
            parent.text,
            parent.hash,
            key,
            layout,
            origin
        ],
    )?;
    Ok(())
}

fn stored_vector(connection: &Connection, hash: &str) -> Result<Option<Vec<u8>>> {
    Ok(connection
        .prepare_cached("SELECT vector FROM documents WHERE hash=?1 AND length(vector)>0 LIMIT 1")?
        .query_row([hash], |row| row.get(0))
        .optional()?)
}

fn delete_scoped(
    transaction: &Transaction<'_>,
    affected: &std::collections::BTreeSet<String>,
) -> Result<usize> {
    let mut chunks = transaction.prepare_cached(
        "DELETE FROM documents WHERE parent_id=?1 AND id NOT IN (SELECT id FROM seen)",
    )?;
    let mut parents = transaction.prepare_cached(
        "DELETE FROM parents WHERE id=?1 AND id NOT IN (SELECT id FROM seen_parents)",
    )?;
    let mut deleted = 0;
    for id in affected {
        deleted += chunks.execute([id])?;
        parents.execute([id])?;
    }
    Ok(deleted)
}

fn write_projection(
    transaction: &Transaction<'_>,
    snapshot: &Snapshot,
    repo: &Repo,
    model: Model,
    complete: bool,
) -> Result<()> {
    transaction.execute(
        "UPDATE retrieval_state SET semantic_ready=?1 WHERE singleton=1",
        [complete],
    )?;
    transaction.execute(
        "INSERT OR REPLACE INTO metadata VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            repo.id,
            model.id,
            model.revision,
            model.dimensions,
            snapshot.digest,
            serde_json::to_string(&snapshot.chunking.strategy)?
        ],
    )?;
    store_search_metadata(transaction, snapshot)
}

fn store_entry_metadata(tx: &Transaction<'_>, parent: &str, values: &UserMetadata) -> Result<()> {
    let fields = serde_json::to_string(values)?;
    tx.prepare_cached(
        "DELETE FROM entry_metadata WHERE parent_id=?1 AND key NOT IN (SELECT key FROM json_each(?2))",
    )?
    .execute(params![parent, fields])?;
    if !values.is_empty() {
        tx.prepare_cached(
            "INSERT INTO entry_metadata SELECT ?1,key,value FROM json_each(?2) WHERE true
             ON CONFLICT(parent_id,key) DO UPDATE SET value=excluded.value WHERE value!=excluded.value",
        )?
        .execute(params![parent, fields])?;
    }
    Ok(())
}

struct ChunkData<'a> {
    provenance: MatchedChunk,
    text: &'a str,
    chunk: &'a Chunk,
}

fn chunk_rows<'a>(parent: &'a Document, layout: &'a [Chunk]) -> Result<Vec<ChunkData<'a>>> {
    let parent_id = &parent.provenance.id;
    let mut occurrences = HashMap::new();
    layout
        .iter()
        .map(|chunk| {
            let text = parent
                .text
                .get(chunk.span.clone())
                .context("invalid cached chunk span")?;
            let digest = hash(text.as_bytes());
            let occurrence = occurrences.entry(digest.clone()).or_insert(0);
            let id = format!(
                "chunk:{}",
                hash(format!("{parent_id}\0{digest}\0{occurrence}").as_bytes())
            );
            *occurrence += 1;
            Ok(ChunkData {
                provenance: MatchedChunk::new(id, digest, parent, chunk),
                text,
                chunk,
            })
        })
        .collect()
}

fn store(
    tx: &Transaction<'_>,
    parent: &Document,
    data: &ChunkData<'_>,
    vector: &[u8],
) -> Result<()> {
    let p = &parent.provenance;
    let c = &data.provenance;
    tx.prepare_cached(
        "INSERT INTO documents VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(id) DO UPDATE SET timestamp=excluded.timestamp, line_start=excluded.line_start,
         line_end=excluded.line_end, chunk=excluded.chunk, vector=excluded.vector, section_start=excluded.section_start, section_end=excluded.section_end
         WHERE timestamp IS NOT excluded.timestamp OR chunk != excluded.chunk OR vector != excluded.vector OR section_start != excluded.section_start OR section_end != excluded.section_end",
    )?.execute(params![c.id, p.kind.as_str(), p.path, p.timestamp, c.line_start, c.line_end,
        data.text, c.content_hash, vector, c.parent_id, serde_json::to_string(c)?, data.chunk.section.start, data.chunk.section.end])?;
    Ok(())
}

fn store_batch(
    tx: &Transaction<'_>,
    embedder: &mut impl Embedder,
    parent: &Document,
    chunks: &[ChunkData<'_>],
) -> Result<usize> {
    if chunks.is_empty() {
        return Ok(0);
    }
    let passages: Vec<_> = chunks.iter().map(|chunk| chunk.text).collect();
    let embeddings = embed_chunk_vectors(embedder, &passages)
        .with_context(|| format!("validate vectors at {}", parent.provenance.path))?;
    for (chunk, blob) in chunks.iter().zip(embeddings) {
        store(tx, parent, chunk, &blob)?;
    }
    Ok(chunks.len())
}

fn embed_chunk_vectors(embedder: &mut impl Embedder, passages: &[&str]) -> Result<Vec<Vec<u8>>> {
    let embeddings = profile::measure(Stage::SyncEmbedding, || embedder.passages(passages))
        .context("embed changed chunks")?;
    ensure!(
        embeddings.len() == passages.len(),
        "model returned the wrong number of embeddings"
    );
    embeddings
        .iter()
        .map(|vector| vectors::encode(vector, embedder.model().dimensions))
        .collect()
}

impl Reader {
    pub(crate) fn freshness(&self) -> Result<Option<String>> {
        if has_input_metadata(&self.conn)? {
            return Ok(self
                .conn
                .query_row(
                    "SELECT stamps FROM snapshot_inputs WHERE singleton=1 AND digest=?1",
                    [&self.digest],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten());
        }
        Ok(None)
    }

    pub(crate) fn input_manifest(&self) -> Result<Option<InputManifest>> {
        input_manifest(&self.conn, &self.digest)
    }

    pub(crate) fn chunk<T>(
        &self,
        id: &str,
        read: impl FnOnce(IndexedRow<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id,kind,path,timestamp,line_start,line_end,text,vector,parent_id,chunk,section_start,section_end
             FROM documents WHERE id=?1",
        )?;
        let mut rows = stmt.query([id])?;
        let row = rows.next()?.context("ranked chunk missing from index")?;
        read(IndexedRow { row })
    }

    pub(crate) fn scan_keyword(
        &self,
        kind: Option<Kind>,
        query: &str,
        indexed_scope: Option<&str>,
        metadata: Option<&str>,
        include: impl Fn(&str) -> bool,
        mut visit: impl FnMut(IndexedRow<'_, '_>, Option<f64>, bool) -> Result<()>,
    ) -> Result<()> {
        let Some(expression) = keyword_expression(query) else {
            return Ok(());
        };
        let query = query.trim();
        let single = !query.contains(char::is_whitespace);
        let parent = uuid::Uuid::parse_str(query).ok().map(|id| id.to_string());
        let path = single
            .then(|| crate::repo::source_path(Path::new(query)).ok())
            .flatten();
        let sha = (single
            && (7..=64).contains(&query.len())
            && query.bytes().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| format!("{}*", query.to_ascii_lowercase()));
        let literal = single.then_some(query);
        let predicate = self.metadata_filter(metadata, "?8")?;
        let (tagged_rows, lexical_scope, exact_scope) = if metadata.is_some() {
            (
                format!(
                    ", tagged AS MATERIALIZED (SELECT rowid FROM documents WHERE true{predicate})"
                ),
                " AND rowid IN (SELECT rowid FROM tagged)",
                " AND d.rowid IN (SELECT rowid FROM tagged)",
            )
        } else {
            (String::new(), "", "")
        };
        let sql = format!(
            "WITH selected AS MATERIALIZED ({SCOPED_ROWS}){tagged_rows}, lexical AS MATERIALIZED (
                SELECT rowid, bm25(chunk_terms) AS quality FROM chunk_terms
                WHERE chunk_terms MATCH ?2 AND (?1 IS NULL OR rowid IN (SELECT rowid FROM selected)){lexical_scope}
             ), exact AS MATERIALIZED (
                SELECT d.rowid FROM documents d WHERE ?3 IS NOT NULL AND d.parent_id=?3
                UNION
                SELECT d.rowid FROM documents d WHERE d.path=?4
                UNION
                SELECT d.rowid FROM documents d
                WHERE instr(?4,'/') > 0 AND NOT EXISTS (SELECT 1 FROM documents WHERE path=?4)
                    AND d.kind='source' AND substr(d.path,-length(?4)-1)='/' || ?4
                UNION
                SELECT d.rowid FROM parents p JOIN documents d ON d.parent_id=p.id
                    WHERE ?5 IS NOT NULL AND json_extract(p.origin,'$[1].sha') GLOB ?5
             ), hits AS (
                SELECT rowid FROM lexical UNION SELECT rowid FROM exact
             )
             SELECT d.id,d.kind,d.path,d.timestamp,d.line_start,d.line_end,d.text,d.vector,
                    d.parent_id,d.chunk,d.section_start,d.section_end,l.quality,
                    (e.rowid IS NOT NULL OR (?6 IS NOT NULL AND instr(lower(d.text),lower(?6)) > 0))
             FROM hits h JOIN documents d ON d.rowid=h.rowid
             LEFT JOIN lexical l ON l.rowid=h.rowid LEFT JOIN exact e ON e.rowid=h.rowid
             WHERE (?7 IS NULL OR d.kind=?7)
                AND (?1 IS NULL OR d.rowid IN (SELECT rowid FROM selected)){exact_scope}",
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let bindings = [
            indexed_scope,
            Some(expression.as_str()),
            parent.as_deref(),
            path.as_ref().and_then(|value| value.to_str()),
            sha.as_deref(),
            literal,
            kind.map(Kind::as_str),
            metadata,
        ];
        let mut rows = stmt.query(params_from_iter(
            bindings
                .into_iter()
                .take(7 + usize::from(metadata.is_some())),
        ))?;
        while let Some(row) = rows.next()? {
            let path = row.get_ref(2)?.as_str()?;
            if include(path) {
                visit(IndexedRow { row }, row.get(12)?, row.get(13)?)
                    .with_context(|| format!("inspect keyword match at {path}"))?;
            }
        }
        Ok(())
    }

    pub(crate) fn has_source_path(&self, path: &Path, recursive: bool) -> Result<bool> {
        let path = path.to_str().context("source path is not UTF-8")?;
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM documents WHERE kind = 'source'
              AND (path = ?1 OR (?2 AND path >= ?1 || '/' AND path < ?1 || '0')))",
            params![path, recursive],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn origin(&self, id: &str) -> Result<(Option<EntryKind>, Option<Commit>)> {
        let value: String =
            self.conn
                .query_row("SELECT origin FROM parents WHERE id=?1", [id], |row| {
                    row.get(0)
                })?;
        Ok(serde_json::from_str(&value)?)
    }

    pub(crate) fn user_metadata(&self, id: &str) -> Result<UserMetadata> {
        if !self.has_entry_metadata {
            return Ok(UserMetadata::new());
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key,value FROM entry_metadata WHERE parent_id=?1")?;
        Ok(stmt
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn metadata_filter(&self, metadata: Option<&str>, binding: &str) -> Result<String> {
        if metadata.is_none() {
            return Ok(String::new());
        }
        ensure!(
            self.has_entry_metadata,
            "entry metadata index is absent; run nunc reindex or nunc reindex --keyword-only"
        );
        Ok(format!(" AND {}", metadata_predicate(binding)))
    }

    pub(crate) fn parent(&self, id: &str) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT text FROM parents WHERE id=?1", [id], |row| {
                row.get(0)
            })?)
    }

    pub(crate) fn pooled_passages(
        &self,
        parent: &str,
        revision: &str,
        limit: usize,
    ) -> Result<Option<PooledPassages>> {
        let mut stmt = self.conn.prepare(
            "SELECT hash, vector, chunk FROM documents WHERE parent_id=?1 ORDER BY hash, id",
        )?;
        let mut rows = stmt.query([parent])?;
        let mut sum = vec![0.0f64; self.dimensions];
        let mut last_hash = String::new();
        let mut count = 0;
        while count < limit {
            let Some(row) = rows.next()? else { break };
            let hash = row.get_ref(0)?.as_str()?;
            if hash == last_hash {
                continue;
            }
            let chunk: MatchedChunk = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
            if chunk.parent_hash != revision {
                continue;
            }
            let vector = vectors::decode(row.get_ref(1)?.as_blob()?, self.dimensions)?;
            let norm = vectors::norm(&vector, self.dimensions)?;
            for (value, component) in sum.iter_mut().zip(vector) {
                *value += f64::from(component) / norm;
            }
            last_hash.clear();
            last_hash.push_str(hash);
            count += 1;
        }
        if count == 0 {
            return Ok(None);
        }
        let vector: Vec<_> = sum
            .into_iter()
            .map(|value| (value / count as f64) as f32)
            .collect();
        Ok(vectors::norm(&vector, self.dimensions)
            .is_ok()
            .then_some(PooledPassages { vector, count }))
    }

    pub(crate) fn scan(
        &self,
        kind: Option<Kind>,
        include: impl Fn(&str) -> bool,
        visit: impl FnMut(IndexedRow<'_, '_>, &[f32]) -> Result<()>,
    ) -> Result<()> {
        self.scan_scoped(kind, None, None, include, visit)
    }

    pub(crate) fn scan_scoped(
        &self,
        kind: Option<Kind>,
        indexed_scope: Option<&str>,
        metadata: Option<&str>,
        include: impl Fn(&str) -> bool,
        mut visit: impl FnMut(IndexedRow<'_, '_>, &[f32]) -> Result<()>,
    ) -> Result<()> {
        let predicate = if indexed_scope.is_some() {
            format!("(?2 IS NULL OR kind=?2) AND rowid IN ({SCOPED_ROWS})")
        } else {
            "(?2 IS NULL OR kind=?2)".to_owned()
        };
        let metadata_predicate = self.metadata_filter(metadata, "?3")?;
        let sql = format!(
            "SELECT id, kind, path, timestamp, line_start, line_end, text, vector, parent_id, chunk, section_start, section_end
             FROM documents WHERE {predicate}{metadata_predicate}"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let bindings = [indexed_scope, kind.map(Kind::as_str), metadata];
        let mut rows = stmt.query(params_from_iter(
            bindings
                .into_iter()
                .take(2 + usize::from(metadata.is_some())),
        ))?;
        while let Some(row) = rows.next()? {
            let path: &str = row.get_ref(2)?.as_str()?;
            if !include(path) {
                continue;
            }
            let blob = row.get_ref(7)?.as_blob()?;
            let vector = vectors::decode(blob, self.dimensions).with_context(|| {
                format!("invalid indexed vector at {path}; run nunc reindex --full")
            })?;
            visit(IndexedRow { row }, &vector)
                .with_context(|| format!("inspect indexed vector at {path}"))?;
        }
        Ok(())
    }
}

fn keyword_expression(query: &str) -> Option<String> {
    let words: Vec<_> = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(32)
        .collect();
    if words.is_empty() {
        return None;
    }
    if !query.trim().contains(char::is_whitespace) {
        Some(format!("\"{}\"", words.join(" ")))
    } else {
        Some(
            words
                .into_iter()
                .map(|word| format!("\"{word}\""))
                .collect::<Vec<_>>()
                .join(" OR "),
        )
    }
}

pub(crate) struct IndexedRow<'row, 'stmt> {
    row: &'row Row<'stmt>,
}

impl IndexedRow<'_, '_> {
    pub(crate) fn id(&self) -> Result<&str> {
        Ok(self.row.get_ref(0)?.as_str()?)
    }

    pub(crate) fn parent_id(&self) -> Result<&str> {
        Ok(self.row.get_ref(8)?.as_str()?)
    }

    pub(crate) fn timestamp(&self) -> Result<Option<&str>> {
        Ok(self.row.get_ref(3)?.as_str_or_null()?)
    }

    pub(crate) fn section(&self) -> Result<std::ops::Range<usize>> {
        Ok(self.row.get(10)?..self.row.get(11)?)
    }

    pub(crate) fn matched(&self) -> Result<Option<MatchedChunk>> {
        Ok(Some(serde_json::from_str(self.row.get_ref(9)?.as_str()?)?))
    }

    pub(crate) fn document(&self) -> Result<(Provenance, String)> {
        let row = self.row;
        let kind = Kind::parse(row.get_ref(1)?.as_str()?)?;
        let source = Provenance {
            id: if kind == Kind::Memory {
                row.get(8)?
            } else {
                row.get(0)?
            },
            kind,
            path: row.get(2)?,
            timestamp: row.get(3)?,
            line_start: row.get(4)?,
            line_end: row.get(5)?,
            matched_chunk: self.matched()?,
            entry_kind: None,
            git: None,
            metadata: Default::default(),
            visibility: None,
        };
        Ok((source, row.get(6)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entries::{self, ContextFields};
    use anyhow::bail;

    const MODEL: Model = Model {
        id: "fixture",
        revision: "1",
        dimensions: 2,
    };

    #[derive(Default)]
    struct Mock {
        invalid: bool,
        calls: usize,
    }

    impl Embedder for Mock {
        fn model(&self) -> Model {
            MODEL
        }

        fn token_offsets(&self, text: &str) -> Result<Vec<(usize, usize)>> {
            Ok(text
                .char_indices()
                .map(|(i, c)| (i, i + c.len_utf8()))
                .collect())
        }

        fn passages(&mut self, passages: &[&str]) -> Result<Vec<Vec<f32>>> {
            self.calls += passages.len();
            if self.invalid {
                bail!("fixture embedding failed");
            }
            Ok(passages.iter().map(|_| vec![1.0, -0.5]).collect())
        }
    }

    struct DuringEmbedding<F> {
        model: Mock,
        action: Option<F>,
    }

    impl<F: FnOnce() -> Result<()>> Embedder for DuringEmbedding<F> {
        fn model(&self) -> Model {
            self.model.model()
        }

        fn token_offsets(&self, text: &str) -> Result<Vec<(usize, usize)>> {
            self.model.token_offsets(text)
        }

        fn passages(&mut self, passages: &[&str]) -> Result<Vec<Vec<f32>>> {
            if let Some(action) = self.action.take() {
                action()?;
            }
            self.model.passages(passages)
        }
    }

    #[test]
    fn scoped_preparation_retries_source_and_index_drift_without_holding_exclusive_locks()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("docs"))?;
        let repo = Repo::new(&root)?;
        repo.configure(&["docs".into()], true)?;
        let scope = SourceScope::Files([PathBuf::from("docs/focus.md")].into());
        let peer_scope = SourceScope::Files([PathBuf::from("docs/peer.md")].into());
        let focus = root.join("docs/focus.md");
        let peer = root.join("docs/peer.md");
        fs::write(&focus, "initial focus")?;
        fs::write(&peer, "initial peer")?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        index.refresh(&mut Mock::default(), true)?;

        fs::write(&focus, "superseded during inference")?;
        let mut mutation = DuringEmbedding {
            model: Mock::default(),
            action: Some(|| {
                let ledger = lockfile(&repo.local().join("memory.lock"))?;
                let index_lock = lockfile(&index.dir.join("index.lock"))?;
                assert!(
                    ledger.try_lock().is_ok(),
                    "ledger lock held during inference"
                );
                assert!(
                    index_lock.try_lock().is_ok(),
                    "index lock held during inference"
                );
                fs::write(&focus, "current after source drift")?;
                Ok(())
            }),
        };
        assert_eq!(index.refresh_sources(&mut mutation, &scope)?.embedded, 1);
        assert_eq!(mutation.model.calls, 2);

        fs::write(&focus, "current after concurrent publication")?;
        fs::write(&peer, "concurrently published peer")?;
        let mut publication = DuringEmbedding {
            model: Mock::default(),
            action: Some(|| {
                index.refresh_sources(&mut Mock::default(), &peer_scope)?;
                Ok(())
            }),
        };
        assert_eq!(index.refresh_sources(&mut publication, &scope)?.embedded, 1);
        assert_eq!(publication.model.calls, 2);
        let reader = index.read(MODEL)?.context("missing index")?;
        assert!(
            reader
                .input_manifest()?
                .context("missing manifest")?
                .same_indexed_content(&Snapshot::read(&repo)?.input_manifest)
        );
        let mut stmt = reader
            .conn
            .prepare("SELECT text FROM documents ORDER BY path")?;
        let words = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            words,
            [
                "current after concurrent publication",
                "concurrently published peer"
            ]
        );
        Ok(())
    }

    #[test]
    fn metadata_only_refresh_preserves_vectors_and_replaces_projection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let receipt = entries::persist_with_metadata(
            &repo,
            "a stable passage",
            entries::parse_metadata(["author=first", "status=active"])?,
        )?;
        let mut model = Mock::default();
        assert_eq!(index.refresh(&mut model, true)?.embedded, 1);
        let owner = receipt.id.to_string();
        let yaml = fs::read_to_string(&receipt.path)?
            .replace("author: first\n", "author: second\n")
            .replace("status: active\n", "");
        fs::write(&receipt.path, yaml)?;
        let manifest = index
            .read(MODEL)?
            .context("missing index")?
            .input_manifest()?;
        assert!(Snapshot::read_journal_scope(&repo, None, manifest)?.is_some());
        assert_eq!(index.refresh(&mut model, false)?.embedded, 0);
        let reader = index.read(MODEL)?.context("missing test index")?;
        assert_eq!(
            reader.user_metadata(&owner)?,
            entries::parse_metadata(["author=second"])?
        );
        let mut scored = 0;
        reader.scan_scoped(
            None,
            None,
            Some(r#"{"author":"second"}"#),
            |_| true,
            |_, vector| {
                assert_eq!(vector, [1.0, -0.5]);
                scored += 1;
                Ok(())
            },
        )?;
        assert_eq!(scored, 1);
        Ok(())
    }

    #[test]
    fn registered_source_probe_detects_replacements_and_deletions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let path = root.join("note.md");
        fs::write(&path, "initial source")?;
        repo.configure(&[PathBuf::from("note.md")], true)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let mut cache = ReadCache::default();
        let selection = SourceScope::Registered;
        assert!(
            index
                .source_watch_changes(MODEL, &selection, &mut cache)?
                .is_none()
        );
        let mut model = Mock::default();
        index.refresh(&mut model, true)?;
        assert_eq!(
            index
                .source_watch_changes(MODEL, &selection, &mut cache)?
                .context("missing observations")?
                .files,
            0
        );

        let replacement = root.join("replacement");
        fs::write(&replacement, "changed source")?;
        fs::rename(replacement, &path)?;
        let changed = index
            .source_watch_changes(MODEL, &selection, &mut cache)?
            .context("missing replacement")?;
        assert_eq!((changed.files, changed.bytes), (1, 14));
        index.refresh_sources(&mut model, &selection)?;
        let parent = crate::documents::source_id(Path::new("note.md"))?;
        let reader = index.read(MODEL)?.context("missing source index")?;
        let stored = reader
            .source_observation(&parent)?
            .context("missing source observation")?;
        let current = crate::documents::Sources::open(&repo)?.inspect(Path::new("note.md"))?;
        assert!(stored.stamp == current && current.is_some());
        drop(reader);

        fs::remove_file(path)?;
        let deleted = index
            .source_watch_changes(MODEL, &selection, &mut cache)?
            .context("missing deletion")?;
        assert_eq!((deleted.files, deleted.bytes), (1, 14));
        assert_ne!(changed, deleted);
        assert_eq!(index.refresh_sources(&mut model, &selection)?.deleted, 1);
        assert!(
            index
                .read(MODEL)?
                .context("missing source index")?
                .source_observation(&parent)?
                .is_none()
        );
        assert_eq!(
            index
                .source_watch_changes(MODEL, &selection, &mut cache)?
                .context("missing observations")?
                .files,
            0
        );
        Ok(())
    }

    #[test]
    fn scoped_refresh_is_incremental_and_leaves_other_inputs_untouched() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("docs/sub"))?;
        fs::create_dir(root.join("docs/submarine"))?;
        let repo = Repo::new(&root)?;
        let scope = Path::new("docs/sub");
        let note = root.join(scope).join("a.md");
        let sibling = root.join("docs/submarine/b.md");
        fs::write(&note, "scoped source")?;
        fs::write(&sibling, "sibling source")?;
        repo.configure(&["docs".into(), "docs/sub".into()], true)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let mut model = Mock::default();
        let mut cache = ReadCache::default();
        let rows = || -> Result<Vec<(String, String)>> {
            let conn = open(&index.path(), true)?;
            let mut stmt = conn.prepare("SELECT path, text FROM documents ORDER BY path")?;
            Ok(stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
        };
        assert_eq!(index.refresh_scoped(&mut model, scope)?.embedded, 1);
        assert_eq!(rows()?, [("docs/sub/a.md".into(), "scoped source".into())]);
        assert!(index.scoped_watch_is_current(MODEL, scope, &mut cache)?);
        index.refresh(&mut model, false)?;

        let memory = entries::persist(&repo, "new memory", ContextFields::default())?;
        fs::write(&sibling, "out-of-scope change")?;
        assert!(index.scoped_watch_is_current(MODEL, scope, &mut cache)?);
        fs::rename(note, root.join(scope).join("renamed.md"))?;
        assert!(!index.scoped_watch_is_current(MODEL, scope, &mut cache)?);
        let report = index.refresh_scoped(&mut model, scope)?;
        assert_eq!((report.embedded, report.deleted), (0, 1));
        assert_eq!(
            rows()?,
            [
                ("docs/sub/renamed.md".into(), "scoped source".into()),
                ("docs/submarine/b.md".into(), "sibling source".into())
            ],
        );
        assert!(index.scoped_watch_is_current(MODEL, scope, &mut cache)?);
        let guard = Guard::acquire(&repo, false)?;
        let reader = index.read(MODEL)?.context("missing index")?;
        assert!(!crate::documents::snapshot_is_current(
            &repo,
            &guard.ledger,
            &reader.digest,
            None,
            || reader.input_manifest(),
        )?);
        drop(reader);
        drop(guard);
        index.refresh(&mut model, false)?;
        assert!(
            rows()?
                .iter()
                .any(|(path, _)| path.ends_with(&format!("{}.md", memory.id)))
        );
        let mut guard = Guard::acquire(&repo, true)?;
        let plan = guard.ledger.forget_plan(&repo, &[memory.id])?;
        guard.forget(&plan)?;
        index.purge(guard.forgotten_ids())?;
        drop(guard);
        fs::write(root.join(scope).join("renamed.md"), "after forget")?;
        assert_eq!(index.refresh_scoped(&mut model, scope)?.embedded, 1);
        let reader = index.read(MODEL)?.context("missing index")?;
        let manifest = reader
            .input_manifest()?
            .context("missing scoped manifest")?;
        assert!(manifest.same_indexed_content(&Snapshot::read(&repo)?.input_manifest));
        assert!(rows()?.iter().all(|(path, _)| !path.starts_with(".nunc")));
        Ok(())
    }

    #[test]
    fn scoped_publication_and_rebuild_produce_equivalent_rows() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("docs/selected"))?;
        let repo = Repo::new(&root)?;
        repo.configure(&["docs".into()], true)?;
        entries::persist_with_metadata(
            &repo,
            "PublicationMarker memory with metadata",
            entries::parse_metadata(["topic=publication"])?,
        )?;
        let original = root.join("docs/selected/original.md");
        let updated = root.join("docs/selected/replacement.md");
        fs::write(&original, "# PublicationMarker\n\nOriginal source")?;
        fs::write(
            root.join("docs/sibling.md"),
            "PublicationMarker untouched source",
        )?;
        let scoped = Index {
            repo: &repo,
            dir: temp.path().join("scoped"),
        };
        let rebuilt = Index {
            repo: &repo,
            dir: temp.path().join("rebuilt"),
        };
        let mut model = Mock::default();
        scoped.refresh(&mut model, true)?;
        fs::remove_file(original)?;
        fs::write(
            updated,
            "# PublicationMarker\n\nReplacement source with new content",
        )?;
        let report = scoped.refresh_scoped(&mut model, Path::new("docs/selected"))?;
        assert_eq!((report.embedded, report.deleted), (1, 1));
        rebuilt.refresh(&mut model, true)?;

        let projection = |index: &Index<'_>| -> Result<Vec<Vec<String>>> {
            let conn = open(&index.path(), true)?;
            [
                "SELECT json_array(id,text,revision,layout_key,json(layout),json(origin))
                   FROM parents ORDER BY id",
                "SELECT json_array(id,kind,path,timestamp,line_start,line_end,text,hash,hex(vector),
                                   parent_id,json(chunk),section_start,section_end)
                   FROM documents ORDER BY id",
                "SELECT json_array(parent_id,key,value) FROM entry_metadata ORDER BY parent_id,key",
                "SELECT json_array(parent_id,revision,json(stamp))
                   FROM source_observations ORDER BY parent_id",
            ]
            .into_iter()
            .map(|sql| {
                let mut statement = conn.prepare(sql)?;
                Ok(statement.query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .collect()
        };
        assert_eq!(projection(&scoped)?, projection(&rebuilt)?);
        let reader = scoped.read(MODEL)?.context("missing scoped projection")?;
        let manifest = reader
            .input_manifest()?
            .context("missing scoped manifest")?;
        assert!(manifest.same_indexed_content(&Snapshot::read(&repo)?.input_manifest));
        Ok(())
    }

    #[test]
    fn retained_reader_observes_commits_and_reopens_after_replacement() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let mut model = Mock::default();
        index.refresh(&mut model, true)?;
        let mut cache = ReadCache::default();
        let open = |cache: &mut ReadCache| {
            index
                .read_mode(MODEL, true, true, cache)?
                .context("missing test index")
        };
        let first = open(&mut cache)?;
        let connection = Rc::clone(&first.conn);
        drop(first);
        entries::persist(&repo, "an incremental document", ContextFields::default())?;
        index.refresh(&mut model, false)?;
        let updated = open(&mut cache)?;
        assert!(Rc::ptr_eq(&connection, &updated.conn));
        assert_eq!(
            updated
                .conn
                .query_row("SELECT count(*) FROM documents", [], |r| r
                    .get::<_, usize>(0))?,
            1
        );
        drop(updated);
        index.refresh(&mut model, true)?;
        let replaced = open(&mut cache)?;
        assert!(!Rc::ptr_eq(&connection, &replaced.conn));
        assert_eq!(
            replaced
                .conn
                .query_row("SELECT count(*) FROM documents", [], |r| r
                    .get::<_, usize>(0))?,
            1
        );
        Ok(())
    }

    #[test]
    fn keyword_migration_reuses_an_existing_vector_index() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let mut model = Mock::default();
        entries::persist(
            &repo,
            "WriterLock serializes publication.",
            ContextFields::default(),
        )?;
        index.refresh(&mut model, false)?;
        {
            let conn = open(&index.path(), false)?;
            conn.execute_batch(
                "DROP TRIGGER chunk_terms_insert; DROP TRIGGER chunk_terms_delete;
                 DROP TRIGGER chunk_terms_update; DROP TABLE chunk_terms; DROP TABLE retrieval_state;",
            )?;
        }
        assert!(index.read(MODEL)?.is_some());
        assert!(index.read_keyword(MODEL).is_err());
        model.invalid = true;
        assert_eq!(index.refresh(&mut model, false)?.embedded, 0);
        let reader = index
            .read_keyword(MODEL)?
            .context("missing keyword index")?;
        let mut matched = 0;
        reader.scan_keyword(
            None,
            "WriterLock",
            None,
            None,
            |_| true,
            |_, bm25, exact| {
                assert!(bm25.is_some_and(|score| score < 0.0));
                assert!(exact);
                matched += 1;
                Ok(())
            },
        )?;
        assert_eq!(matched, 1);
        Ok(())
    }

    #[test]
    fn passage_pool_is_bounded_deduplicated_and_revision_checked() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let body = "## Repeated\n\nSerialize database writes.\n\n## Repeated\n\nSerialize database writes.\n\n## Different\n\nVerify the retry limit.\n";
        let entry = entries::persist(&repo, body, ContextFields::default())?;
        let mut model = Mock::default();
        let total = index.refresh(&mut model, false)?.documents;
        let reader = index.read(MODEL)?.context("missing index")?;
        let (id, revision) = (entry.id.to_string(), hash(body.as_bytes()));
        let all = reader
            .pooled_passages(&id, &revision, usize::MAX)?
            .context("expected pooled passages")?;
        assert!(all.count >= 2);
        assert!(all.count < total);
        let bounded = reader
            .pooled_passages(&id, &revision, 1)?
            .context("expected bounded pool")?;
        assert_eq!(bounded.count, 1);
        assert_eq!(all.vector, bounded.vector);
        assert!(
            reader
                .pooled_passages(&id, "obsolete revision", 64)?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn unchanged_chunk_keeps_its_identity_and_embedding_after_line_shift() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        let path = root.join("design.md");
        let original = "# Before\n\nA changing note.\n\n## Stable\n\nUnchanged writer policy.\n";
        fs::write(&path, original)?;
        repo.configure(&["design.md".into()], true)?;
        let mut model = Mock::default();
        assert_eq!(index.refresh(&mut model, false)?.embedded, 2);
        let stable = || -> Result<(String, usize)> {
            let reader = index.read(MODEL)?.context("missing index")?;
            let mut found = None;
            reader.scan(
                None,
                |_| true,
                |row, _| {
                    let chunk = row.matched()?.context("missing provenance")?;
                    if chunk
                        .heading_path
                        .last()
                        .is_some_and(|heading| heading == "Stable")
                    {
                        found = Some((chunk.id, chunk.line_start));
                    }
                    Ok(())
                },
            )?;
            found.context("missing stable chunk")
        };
        let first = stable()?;
        fs::write(
            path,
            original.replace("A changing note.", "A changing note.\nA second line."),
        )?;
        assert_eq!(index.refresh(&mut model, false)?.embedded, 1);
        let second = stable()?;
        assert_eq!(first.0, second.0);
        assert_eq!(second.1, first.1 + 1);
        Ok(())
    }

    #[test]
    fn reconcile_reuses_vectors_rolls_back_and_rebuilds() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir(&root)?;
        let repo = Repo::new(&root)?;
        let index = Index {
            repo: &repo,
            dir: temp.path().join("state"),
        };
        assert!(index.read(MODEL)?.is_none());
        let mut model = Mock::default();
        let entry = entries::persist(&repo, "first decision", ContextFields::default())?;
        let path = root.join("design.md");
        fs::write(&path, "Original source\n")?;
        repo.configure(&["design.md".into()], true)?;
        let first = index.refresh(&mut model, false)?;
        assert_eq!((first.documents, first.embedded, first.deleted), (2, 2, 0));
        assert_eq!(index.refresh(&mut model, false)?.embedded, 0);
        let original = index.read(MODEL)?.context("no index")?.digest;
        assert!(
            index
                .read(Model {
                    dimensions: 3,
                    ..MODEL
                })
                .is_err()
        );

        fs::remove_file(entry.path)?;
        fs::write(path, "Modified source\n")?;
        model.invalid = true;
        assert!(index.refresh(&mut model, false).is_err());
        assert!(index.refresh(&mut model, true).is_err());
        assert_eq!(index.read(MODEL)?.context("no index")?.digest, original);
        model.invalid = false;
        let next = index.refresh(&mut model, false)?;
        assert_eq!((next.documents, next.embedded, next.deleted), (1, 1, 2));
        let reader = index.read(MODEL)?.context("no index")?;
        reader.scan(
            None,
            |_| true,
            |row, vector| {
                assert_eq!(vector, [1.0, -0.5]);
                let (source, text) = row.document()?;
                assert_eq!(source.path, "design.md");
                assert_eq!(source.line_start, Some(1));
                assert_eq!(source.kind, Kind::Source);
                assert_eq!(text, "Modified source\n");
                Ok(())
            },
        )?;
        drop(reader);
        fs::write(index.path(), b"corrupt database")?;
        assert!(index.read(MODEL).is_err());
        assert_eq!(index.refresh(&mut model, true)?.embedded, 1);
        assert!(index.read(MODEL)?.is_some());

        let other = temp.path().join("other");
        fs::create_dir(&other)?;
        let other = Repo::new(&other)?;
        assert_ne!(other.id, repo.id);
        let mistaken = Index {
            repo: &other,
            dir: index.dir.clone(),
        };
        assert!(mistaken.read(MODEL).is_err());
        Ok(())
    }
}
