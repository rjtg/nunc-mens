use crate::chunk::{Chunk, Settings};
use crate::entries::{self, Commit, EntryKind};
use crate::fs::{bounded_read, private_dir};
use crate::ledger::{Ledger, Visibility};
use crate::reindex_progress::{self, Phase, Progress};
use crate::repo::{Config, Repo, SourceLocation, excluded, hash};
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use rustix::fs::{Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Memory,
    Source,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Source => "source",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "memory" => Ok(Self::Memory),
            "source" => Ok(Self::Source),
            _ => bail!("unknown indexed document kind"),
        }
    }

    pub(crate) fn is_markdown(self, path: &Path) -> bool {
        self == Self::Memory
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["md", "markdown", "mdown"]
                        .iter()
                        .any(|name| ext.eq_ignore_ascii_case(name))
                })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Provenance {
    pub id: String,
    pub kind: Kind,
    pub path: String,
    pub timestamp: Option<String>,
    pub line_start: Option<usize>,
    pub line_end: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_chunk: Option<MatchedChunk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_kind: Option<EntryKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<Commit>,
    #[serde(skip_serializing_if = "entries::UserMetadata::is_empty")]
    pub metadata: entries::UserMetadata,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Visibility>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct MatchedChunk {
    pub id: String,
    pub parent_id: String,
    pub content_hash: String,
    pub parent_hash: String,
    pub heading_path: Vec<String>,
    pub line_start: usize,
    pub line_end: usize,
    #[serde(default)]
    pub byte_start: usize,
    #[serde(default)]
    pub byte_end: usize,
}

impl MatchedChunk {
    pub fn new(id: String, hash: String, parent: &Document, chunk: &Chunk) -> Self {
        Self {
            id,
            parent_id: parent.provenance.id.clone(),
            content_hash: hash,
            parent_hash: parent.hash.clone(),
            heading_path: chunk.headings.clone(),
            line_start: chunk.lines[0],
            line_end: chunk.lines[1],
            byte_start: chunk.span.start,
            byte_end: chunk.span.end,
        }
    }
}

pub(crate) struct Document {
    pub provenance: Provenance,
    pub text: String,
    pub hash: String,
    pub markdown: bool,
}

impl Document {
    fn new(provenance: Provenance, text: String, markdown: bool) -> Self {
        let hash = hash(text.as_bytes());
        Self {
            provenance,
            text,
            hash,
            markdown,
        }
    }
}

pub(crate) struct Snapshot {
    pub documents: Vec<Document>,
    pub digest: String,
    pub chunking: Settings,
    pub freshness: Option<String>,
    pub input_manifest: InputManifest,
    pub affected_parents: Option<BTreeSet<String>>,
    // None replaces the full source projection. A journal publication has an empty selection.
    pub observed_sources: Option<Vec<PathBuf>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SourceChanges {
    pub files: usize,
    pub bytes: u64,
    digest: [u8; 32],
}

pub(crate) enum SourceScope {
    Registered,
    Tree(PathBuf),
    Files(BTreeSet<PathBuf>),
}

pub(crate) struct ScopedSnapshot {
    pub snapshot: Snapshot,
    paths: BTreeSet<PathBuf>,
    observed: BTreeMap<PathBuf, Option<SourceStamp>>,
}

pub(crate) struct JournalSnapshot {
    pub snapshot: Snapshot,
    changed: BTreeMap<PathBuf, uuid::Uuid>,
    pub cleanup_pending: bool,
}

impl JournalSnapshot {
    pub(crate) fn unchanged(&self, repo: &Repo, ledger: &Ledger) -> Result<bool> {
        if self.snapshot.input_manifest.basis
            != format!("{:x}", configuration_digest(&repo.config()?)?.finalize())
        {
            return Ok(false);
        }
        for (path, id) in &self.changed {
            let expected = self.snapshot.input_manifest.journal.get(path);
            if ledger.forgotten(*id) {
                if expected.is_some() {
                    return Ok(false);
                }
                continue;
            }
            let full_path = repo.root.join(path);
            match (expected, entries::open(&full_path)) {
                (Some(state), Ok(file))
                    if state.indexed == state.included_now(ledger)
                        && state.file.stamp == Some(stamp(&file.metadata()?)) => {}
                (None, Err(error)) if crate::fs::missing(&error) => {}
                (_, Err(error)) if !crate::fs::missing(&error) => return Err(error),
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

impl ScopedSnapshot {
    pub(crate) fn has_changes(&self) -> bool {
        !self.observed.is_empty()
    }

    pub(crate) fn same_paths(&self, repo: &Repo, scope: &SourceScope) -> Result<bool> {
        Ok(scope.discover(repo)? == self.paths)
    }

    pub(crate) fn sources_unchanged(&self, repo: &Repo, scope: &SourceScope) -> Result<bool> {
        let config = scope.config(repo)?;
        if self.snapshot.input_manifest.basis
            != format!("{:x}", configuration_digest(&config)?.finalize())
        {
            return Ok(false);
        }
        let mut sources = Sources::open(repo)?;
        for (path, expected) in &self.observed {
            if source_stamp(sources.file(path)?.as_ref())? != *expected {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl SourceScope {
    pub(crate) fn config(&self, repo: &Repo) -> Result<Config> {
        let config = repo.config()?;
        let require_registered = |path: &Path| {
            ensure!(
                config.sources.iter().any(|root| path.starts_with(root)),
                "source is outside the registered sources: {}",
                path.display()
            );
            Ok(())
        };
        match self {
            Self::Registered => (),
            Self::Tree(root) => require_registered(root)?,
            Self::Files(paths) => {
                for path in paths {
                    require_registered(path)?;
                }
            }
        }
        Ok(config)
    }

    fn includes(&self, path: &Path) -> bool {
        match self {
            Self::Registered => true,
            Self::Tree(root) => path.starts_with(root),
            Self::Files(paths) => paths.contains(path),
        }
    }

    fn discover(&self, repo: &Repo) -> Result<BTreeSet<PathBuf>> {
        match self {
            Self::Registered => source_files(repo, &repo.config()?.sources),
            Self::Tree(root) => source_files(repo, std::slice::from_ref(root)),
            Self::Files(paths) => {
                let mut present = Vec::new();
                for path in paths {
                    if repo.source_location(path)? == SourceLocation::File {
                        present.push(path.clone());
                    }
                }
                let mut discovered = source_files(repo, &present)?;
                discovered.retain(|path| paths.contains(path));
                Ok(discovered)
            }
        }
    }
}

impl Snapshot {
    pub(crate) fn read_journal_scope(
        repo: &Repo,
        id: Option<uuid::Uuid>,
        previous: Option<InputManifest>,
    ) -> Result<Option<JournalSnapshot>> {
        let config = repo.config()?;
        let basis = format!("{:x}", configuration_digest(&config)?.finalize());
        let initialized = previous.is_some();
        let mut manifest = previous.unwrap_or_else(|| InputManifest {
            basis: basis.clone(),
            files: BTreeMap::new(),
            journal: BTreeMap::new(),
        });
        ensure!(
            manifest.basis == basis,
            "index configuration changed; run nunc reindex"
        );
        let ledger = Ledger::read(repo)?;
        let paths = match id {
            Some(id) if ledger.forgotten(id) => BTreeSet::new(),
            Some(id) => [entries::path(repo, id)
                .strip_prefix(&repo.root)?
                .to_path_buf()]
            .into(),
            None => memory_paths(repo, &ledger)?,
        };
        let mut documents = Vec::new();
        let mut changed = BTreeMap::new();
        let mut affected = BTreeSet::new();
        if id.is_none() {
            for path in manifest
                .journal
                .keys()
                .filter(|path| !paths.contains(*path))
            {
                let id = journal_id(path)?;
                changed.insert(path.clone(), id);
                affected.insert(id.to_string());
            }
            manifest.journal.retain(|path, _| paths.contains(path));
        }
        for path in paths {
            let id = journal_id(&path)?;
            let full_path = repo.root.join(&path);
            let file = match entries::open(&full_path) {
                Ok(file) => file,
                Err(error) if crate::fs::missing(&error) => {
                    // Re-observe an entry moved or removed during discovery.
                    if manifest.journal.remove(&path).is_some() {
                        changed.insert(path, id);
                        affected.insert(id.to_string());
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            let observed = Some(stamp(&file.metadata()?));
            let previous = manifest.journal.get(&path);
            if previous.is_some_and(|state| {
                state.indexed == state.included_now(&ledger)
                    && same_source_stamp(Some(&state.file), &observed)
            }) {
                continue;
            }
            let (mut state, document) = read_journal(&full_path, &file, &ledger)?;
            ensure!(
                observed == Some(stamp(&file.metadata()?)),
                "memory changed while reading"
            );
            if previous.and_then(|state| state.revision(state.indexed))
                != state.revision(state.indexed)
            {
                affected.insert(id.to_string());
                documents.extend(document);
            }
            state.file.stamp = observed;
            changed.insert(path.clone(), id);
            manifest.journal.insert(path, state);
        }
        let mut cleanup_pending = false;
        if id.is_none() {
            for id in ledger.tombstones() {
                match entries::path(repo, id).symlink_metadata() {
                    Ok(_) => {
                        cleanup_pending = true;
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(error).context("inspect forgotten entry pending cleanup");
                    }
                }
            }
        }
        if initialized && changed.is_empty() && !cleanup_pending {
            return Ok(None);
        }
        Ok(Some(JournalSnapshot {
            changed,
            cleanup_pending,
            snapshot: Self {
                affected_parents: Some(affected),
                observed_sources: Some(Vec::new()),
                documents,
                digest: manifest.projection_digest()?,
                chunking: config.chunking,
                freshness: None,
                input_manifest: manifest,
            },
        }))
    }

    pub(crate) fn read(repo: &Repo) -> Result<Self> {
        Self::read_with_progress(repo, None)
    }

    pub(crate) fn read_with_progress(repo: &Repo, progress: Option<&Progress>) -> Result<Self> {
        reindex_progress::step(progress, Phase::Discovering)?;
        let config = repo.config()?;
        let ledger = Ledger::read(repo)?;
        let mut documents = Vec::new();
        let mut fingerprint = Freshness::new(&config, &ledger)?;
        let mut journal = BTreeMap::new();
        let memories = memory_paths(repo, &ledger)?;
        let total = memories.len();
        for (done, path) in memories.into_iter().enumerate() {
            reindex_progress::step(progress, Phase::Reading("memories", done, total))?;
            let full_path = repo.root.join(&path);
            let file = entries::open(&full_path)?;
            let before = stamp(&file.metadata()?);
            let (mut state, document) = read_journal(&full_path, &file, &ledger)?;
            let stable = before == stamp(&file.metadata()?);
            fingerprint.reliable &= stable;
            state.file.stamp = stable.then_some(before);
            fingerprint.record(&path, state.file.stamp.as_ref());
            journal.insert(path, state);
            documents.extend(document);
        }
        let mut input_manifest = InputManifest {
            basis: fingerprint.basis.clone(),
            files: BTreeMap::new(),
            journal,
        };
        reindex_progress::step(progress, Phase::Discovering)?;
        let mut sources = Sources::open(repo)?;
        let paths = source_files(repo, &config.sources)?;
        let total = paths.len();
        for (done, path) in paths.into_iter().enumerate() {
            reindex_progress::step(progress, Phase::Reading("sources", done, total))?;
            let (state, document) = read_source(&path, sources.file(&path)?)?;
            documents.extend(document);
            fingerprint.record(&path, state.stamp.as_ref());
            input_manifest.files.insert(path, state);
        }
        documents.sort_unstable_by(|a, b| a.provenance.id.cmp(&b.provenance.id));
        let mut digest = configuration_digest(&config)?;
        hash_documents(&mut digest, &documents)?;
        Ok(Self {
            documents,
            digest: format!("{:x}", digest.finalize()),
            chunking: config.chunking,
            freshness: fingerprint.finish(),
            input_manifest,
            affected_parents: None,
            observed_sources: None,
        })
    }

    pub(crate) fn read_scoped(
        repo: &Repo,
        scope: &SourceScope,
        previous: Option<InputManifest>,
    ) -> Result<ScopedSnapshot> {
        let config = scope.config(repo)?;
        let basis = format!("{:x}", configuration_digest(&config)?.finalize());
        let mut manifest = previous.unwrap_or_else(|| InputManifest {
            basis: basis.clone(),
            files: BTreeMap::new(),
            journal: BTreeMap::new(),
        });
        ensure!(
            manifest.basis == basis,
            "index configuration changed; run nunc reindex"
        );
        let paths = scope.discover(repo)?;
        let mut affected = BTreeSet::new();
        let mut documents = Vec::new();
        let mut observed = BTreeMap::new();
        let mut sources = Sources::open(repo)?;
        for path in manifest
            .files
            .keys()
            .filter(|p| scope.includes(p) && !paths.contains(*p))
        {
            affected.insert(source_id(path)?);
            observed.insert(path.clone(), source_stamp(sources.file(path)?.as_ref())?);
        }
        manifest
            .files
            .retain(|path, _| !scope.includes(path) || paths.contains(path));
        for path in &paths {
            let file = sources.file(path)?;
            let current = source_stamp(file.as_ref())?;
            let previous = manifest.files.get(path);
            if same_source_stamp(previous, &current) {
                continue;
            }
            let (state, document) = read_source(path, file)?;
            if state.revision.as_ref() != previous.and_then(|state| state.revision.as_ref()) {
                affected.insert(source_id(path)?);
                documents.extend(document);
            }
            observed.insert(path.clone(), state.stamp.clone());
            manifest.files.insert(path.clone(), state);
        }
        // A scoped refresh does not observe the entire repository. Its manifest
        // preserves previous revisions for out-of-scope paths.
        Ok(ScopedSnapshot {
            snapshot: Self {
                documents,
                digest: manifest.projection_digest()?,
                chunking: config.chunking,
                freshness: None,
                input_manifest: manifest,
                affected_parents: Some(affected),
                observed_sources: Some(observed.keys().cloned().collect()),
            },
            paths,
            observed,
        })
    }
}

pub(crate) fn scoped_config(repo: &Repo, scope: &Path) -> Result<Config> {
    SourceScope::Tree(scope.to_path_buf()).config(repo)
}

fn same_source_stamp(previous: Option<&SourceState>, observed: &Option<SourceStamp>) -> bool {
    previous.is_some_and(|state| match observed {
        Some(stamp) => stamp.changed.1 != 0 && state.stamp.as_ref() == Some(stamp),
        None => state.revision.is_none() && state.stamp.is_none(),
    })
}

fn read_source(path: &Path, file: Option<File>) -> Result<(SourceState, Option<Document>)> {
    let Some(file) = file else {
        return Ok((
            SourceState {
                stamp: None,
                revision: None,
            },
            None,
        ));
    };
    let meta = file.metadata()?;
    let before = stamp(&meta);
    let document = source_text(&file, &meta, path)?
        .map(|text| source_document(path, text))
        .transpose()?;
    let revision = document.as_ref().map(|doc| doc.hash.clone());
    ensure!(
        before == stamp(&file.metadata()?),
        "source changed while reading {}; retry after the write finishes",
        path.display()
    );
    Ok((
        SourceState {
            stamp: Some(before),
            revision,
        },
        document,
    ))
}

fn hash_documents(digest: &mut Sha256, documents: &[Document]) -> Result<()> {
    for doc in documents {
        digest.update(serde_json::to_vec(&doc.provenance)?);
        digest.update(doc.hash.as_bytes());
    }
    Ok(())
}

fn configuration_digest(config: &Config) -> Result<Sha256> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&(&config.sources, &config.chunking))?);
    Ok(digest)
}

struct Freshness {
    basis: String,
    digest: Sha256,
    reliable: bool,
}

impl Freshness {
    fn new(config: &Config, ledger: &Ledger) -> Result<Self> {
        let mut digest = configuration_digest(config)?;
        let basis = format!("{:x}", digest.clone().finalize());
        digest.update(b"nunc-input-stamps-v2");
        let mut summaries = Sha256::new();
        for id in ledger.published_summary_ids() {
            summaries.update(id.as_bytes());
        }
        digest.update(summaries.finalize());
        Ok(Self {
            basis,
            digest,
            reliable: true,
        })
    }

    fn record(&mut self, path: &Path, stamp: Option<&SourceStamp>) {
        let path = path.as_os_str().as_bytes();
        self.digest.update((path.len() as u64).to_le_bytes());
        self.digest.update(path);
        if let Some(stamp) = stamp {
            self.digest.update([1]);
            self.reliable &= stamp.changed.1 != 0;
            for field in stamp.fields {
                self.digest.update(field.to_le_bytes());
            }
            for field in [
                stamp.changed.0,
                stamp.changed.1,
                stamp.modified.0,
                stamp.modified.1,
            ] {
                self.digest.update(field.to_le_bytes());
            }
        } else {
            self.digest.update([0]);
        }
    }

    fn finish(self) -> Option<String> {
        self.reliable
            .then(|| format!("v2:{:x}", self.digest.finalize()))
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct InputManifest {
    basis: String,
    files: BTreeMap<PathBuf, SourceState>,
    journal: BTreeMap<PathBuf, JournalState>,
}

impl InputManifest {
    pub(crate) fn source_paths(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    pub(crate) fn source_revision(&self, path: &Path) -> Option<(&str, Option<&SourceStamp>)> {
        let state = self.files.get(path)?;
        Some((state.revision.as_deref()?, state.stamp.as_ref()))
    }

    pub(crate) fn projection_digest(&self) -> Result<String> {
        Ok(format!("scope:{}", hash(&serde_json::to_vec(self)?)))
    }

    pub(crate) fn remove_memory(&mut self, id: uuid::Uuid) {
        self.journal
            .remove(Path::new(&format!(".nunc/entries/{id}.md")));
    }

    pub(crate) fn same_indexed_content(&self, other: &Self) -> bool {
        fn sources(index: &InputManifest) -> impl Iterator<Item = (&PathBuf, &str)> {
            index
                .files
                .iter()
                .filter_map(|(path, state)| Some((path, state.revision.as_deref()?)))
        }
        fn journal(index: &InputManifest) -> impl Iterator<Item = (&PathBuf, &str)> {
            index
                .journal
                .iter()
                .filter_map(|(path, state)| Some((path, state.revision(state.indexed)?)))
        }
        self.basis == other.basis
            && sources(self).eq(sources(other))
            && journal(self).eq(journal(other))
    }

    pub(crate) fn source_changes(
        &self,
        repo: &Repo,
        selection: &SourceScope,
    ) -> Result<Option<SourceChanges>> {
        let config = selection.config(repo)?;
        if self.basis != format!("{:x}", configuration_digest(&config)?.finalize()) {
            return Ok(None);
        }
        let paths = selection.discover(repo)?;
        let mut changes = SourceChanges::default();
        let mut digest = Sha256::new();
        let mut record = |path: &Path,
                          observed: Option<&SourceStamp>,
                          previous: Option<&SourceStamp>|
         -> Result<()> {
            changes.files += 1;
            changes.bytes = changes
                .bytes
                .saturating_add(observed.or(previous).map_or(0, |stamp| stamp.fields[2]));
            digest.update(serde_json::to_vec(&(path, observed))?);
            Ok(())
        };
        for (path, previous) in self
            .files
            .iter()
            .filter(|(path, _)| selection.includes(path) && !paths.contains(*path))
        {
            record(path, None, previous.stamp.as_ref())?;
        }
        if !paths.is_empty() {
            let mut sources = Sources::open(repo)?;
            for path in paths {
                let observed = source_stamp(sources.file(&path)?.as_ref())?;
                let previous = self.files.get(&path);
                if !same_source_stamp(previous, &observed) {
                    record(
                        &path,
                        observed.as_ref(),
                        previous.and_then(|state| state.stamp.as_ref()),
                    )?;
                }
            }
        }
        changes.digest = digest.finalize().into();
        Ok(Some(changes))
    }
}

#[derive(Deserialize, Serialize)]
struct SourceState {
    stamp: Option<SourceStamp>,
    revision: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct JournalState {
    file: SourceState,
    summary: Option<uuid::Uuid>,
    indexed: bool,
}

impl JournalState {
    fn revision(&self, included: bool) -> Option<&str> {
        if included {
            self.file.revision.as_deref()
        } else {
            None
        }
    }

    fn included_now(&self, ledger: &Ledger) -> bool {
        self.summary.is_none_or(|id| ledger.summary_published(id))
    }
}

fn read_journal(
    path: &Path,
    file: &File,
    ledger: &Ledger,
) -> Result<(JournalState, Option<Document>)> {
    let entry = entries::read_file(path, file)?;
    let indexed = !ledger.pending_summary(&entry);
    let summary = (entry.metadata.kind == EntryKind::Consolidation).then_some(entry.metadata.id);
    let doc = memory_document(entry);
    let mut hash = Sha256::new();
    hash_documents(&mut hash, std::slice::from_ref(&doc))?;
    let state = JournalState {
        file: SourceState {
            stamp: None,
            revision: Some(format!("{:x}", hash.finalize())),
        },
        summary,
        indexed,
    };
    Ok((state, indexed.then_some(doc)))
}

struct InputObservations {
    basis: String,
    fingerprint: Option<String>,
    observed: Vec<(PathBuf, Option<SourceStamp>)>,
    journal: Vec<(PathBuf, SourceStamp)>,
}

impl InputObservations {
    fn read(repo: &Repo, ledger: &Ledger) -> Result<Self> {
        let config = repo.config()?;
        let mut fingerprint = Freshness::new(&config, ledger)?;
        let mut journal = Vec::new();
        for path in memory_paths(repo, ledger)? {
            let file = entries::open(&repo.root.join(&path))?;
            let state = stamp(&file.metadata()?);
            fingerprint.record(&path, Some(&state));
            journal.push((path, state));
        }
        let paths = source_files(repo, &config.sources)?;
        let mut sources = Sources::open(repo)?;
        let mut observed = Vec::with_capacity(paths.len());
        for path in paths {
            let stamp = sources
                .file(&path)?
                .map(|file| file.metadata().map(|metadata| stamp(&metadata)))
                .transpose()?;
            fingerprint.record(&path, stamp.as_ref());
            observed.push((path, stamp));
        }
        Ok(Self {
            basis: fingerprint.basis.clone(),
            fingerprint: fingerprint.finish(),
            observed,
            journal,
        })
    }

    fn journal_matches(
        &self,
        ledger: &Ledger,
        mut expected: BTreeMap<PathBuf, JournalState>,
        mut reopen: impl FnMut(&Path) -> Result<JournalState>,
    ) -> Result<bool> {
        let mut unchanged = true;
        for (path, observed) in &self.journal {
            let previous = expected.remove(path);
            let old_revision = previous
                .as_ref()
                .and_then(|state| state.revision(state.indexed));
            if observed.changed.1 != 0
                && let Some(state) = &previous
                && state.file.stamp.as_ref() == Some(observed)
            {
                unchanged &= state.revision(state.included_now(ledger)) == old_revision;
            } else {
                let current = reopen(path)?;
                unchanged &= current.revision(current.indexed) == old_revision;
            }
        }
        Ok(unchanged && expected.values().all(|state| !state.indexed))
    }

    fn matches_manifest(
        self,
        mut files: BTreeMap<PathBuf, SourceState>,
        mut revision_for: impl FnMut(&Path) -> Result<Option<String>>,
    ) -> Result<bool> {
        let mut unchanged = true;
        for (path, observed) in self.observed {
            let expected = files.remove(&path);
            if observed.as_ref().is_some_and(|stamp| stamp.changed.1 != 0)
                && expected
                    .as_ref()
                    .is_some_and(|state| state.stamp == observed)
            {
                continue;
            }
            let revision = if observed.is_some() {
                revision_for(&path)?
            } else {
                None
            };
            unchanged &= revision == expected.and_then(|state| state.revision);
        }
        Ok(unchanged && files.values().all(|file| file.revision.is_none()))
    }
}

pub(crate) fn snapshot_is_current(
    repo: &Repo,
    ledger: &Ledger,
    digest: &str,
    fingerprint: Option<&str>,
    load_manifest: impl FnOnce() -> Result<Option<InputManifest>>,
) -> Result<bool> {
    let observed = fingerprint
        .map(|_| InputObservations::read(repo, ledger))
        .transpose()?;
    if let Some(observed) = &observed
        && fingerprint == observed.fingerprint.as_deref()
    {
        return Ok(true);
    }
    if let Some(manifest) = load_manifest()? {
        let observed = match observed {
            Some(observed) => observed,
            None => InputObservations::read(repo, ledger)?,
        };
        let journal_matches = observed.journal_matches(ledger, manifest.journal, |path| {
            let path = repo.root.join(path);
            read_journal(&path, &entries::open(&path)?, ledger).map(|(state, _)| state)
        })?;
        let unchanged = observed.basis == manifest.basis && journal_matches;
        let mut sources = Sources::open(repo)?;
        let sources_match = observed.matches_manifest(manifest.files, |path| {
            // Reopen safely. A changed path can have changed again since enumeration.
            Ok(sources
                .file(path)?
                .map(|file| source_text(&file, &file.metadata()?, path))
                .transpose()?
                .flatten()
                .map(|text| hash(text.as_bytes())))
        })?;
        return Ok(unchanged && sources_match);
    }
    Ok(Snapshot::read(repo)?.digest == digest)
}

pub(crate) fn reference_source(repo: &Repo, path: &Path) -> Result<Option<Document>> {
    if source_files(repo, &[path.to_path_buf()])?.contains(path)
        && let Some(file) = Sources::open(repo)?.file(path)?
        && let Some(text) = source_text(&file, &file.metadata()?, path)?
    {
        return Ok(Some(source_document(path, text)?));
    }
    Ok(None)
}

fn source_document(path: &Path, text: String) -> Result<Document> {
    let name = path.to_str().context("source path must be UTF-8")?;
    Ok(Document::new(
        Provenance {
            id: source_id(path)?,
            kind: Kind::Source,
            path: name.to_owned(),
            timestamp: None,
            line_start: None,
            line_end: None,
            matched_chunk: None,
            entry_kind: None,
            git: None,
            metadata: Default::default(),
            visibility: None,
        },
        text,
        Kind::Source.is_markdown(path),
    ))
}

pub(crate) fn source_id(path: &Path) -> Result<String> {
    let name = path.to_str().context("source path must be UTF-8")?;
    Ok(format!("source:{}", hash(name.as_bytes())))
}

fn memory_paths(repo: &Repo, ledger: &Ledger) -> Result<BTreeSet<PathBuf>> {
    let dir = repo.entries();
    match fs::symlink_metadata(&dir) {
        Ok(_) => private_dir(&dir)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(err) => return Err(err).with_context(|| format!("inspect {}", dir.display())),
    }
    let mut result = BTreeSet::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("list {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        if path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| uuid::Uuid::parse_str(stem).ok())
            .is_some_and(|id| ledger.forgotten(id))
        {
            continue;
        }
        result.insert(path.strip_prefix(&repo.root)?.to_path_buf());
    }
    Ok(result)
}

fn journal_id(path: &Path) -> Result<uuid::Uuid> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| uuid::Uuid::parse_str(stem).ok())
        .with_context(|| format!("invalid memory filename {}", path.display()))
}

fn memory_document(entry: entries::Entry) -> Document {
    let id = entry.metadata.id.to_string();
    Document::new(
        Provenance {
            path: format!(".nunc/entries/{id}.md"),
            id,
            kind: Kind::Memory,
            timestamp: Some(entry.metadata.timestamp.to_rfc3339()),
            line_start: None,
            line_end: None,
            matched_chunk: None,
            entry_kind: Some(entry.metadata.kind),
            git: entry.metadata.commit,
            metadata: entry.metadata.custom,
            visibility: None,
        },
        entry.body,
        true,
    )
}

pub(crate) fn memories(repo: &Repo, ledger: &Ledger) -> Result<Vec<Document>> {
    let mut documents = Vec::new();
    for path in memory_paths(repo, ledger)? {
        let entry = entries::read(&repo.root.join(path))?;
        if !ledger.pending_summary(&entry) {
            documents.push(memory_document(entry));
        }
    }
    Ok(documents)
}

fn source_files(repo: &Repo, roots: &[PathBuf]) -> Result<BTreeSet<PathBuf>> {
    let mut present = Vec::new();
    for path in roots {
        if repo.validate_source(path, true)? {
            present.push(path.clone());
        }
    }
    if present.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut files = BTreeSet::new();
    if repo.git {
        let output = Command::new("git")
            .args([
                "--literal-pathspecs",
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
            ])
            .args(present)
            .current_dir(&repo.root)
            .output()
            .context("enumerate configured Git sources")?;
        if !output.status.success() {
            bail!(
                "enumerate configured Git sources: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        files.extend(output.stdout.split(|byte| *byte == 0).filter_map(|bytes| {
            let path = std::str::from_utf8(bytes).ok()?;
            (!path.is_empty()).then(|| PathBuf::from(path))
        }));
    } else {
        let anchor = repo.root.clone();
        let walk = ignore::WalkBuilder::new(&repo.root)
            .hidden(false)
            .parents(false)
            .require_git(false)
            .filter_entry(move |entry| {
                let Ok(path) = entry.path().strip_prefix(&anchor) else {
                    return false;
                };
                !excluded(path)
                    && present
                        .iter()
                        .any(|root| path.starts_with(root) || root.starts_with(path))
            })
            .build();
        for entry in walk {
            let entry = entry.context("enumerate configured standalone sources")?;
            if let Some(error) = entry.error() {
                return Err(anyhow::anyhow!("{error}")).context("read standalone ignore rules");
            }
            if entry.file_type().is_some_and(|kind| kind.is_file()) {
                files.insert(entry.path().strip_prefix(&repo.root)?.to_path_buf());
            }
        }
    }
    files.retain(|path| path.to_str().is_some() && !excluded(path));
    Ok(files)
}

pub(crate) struct Sources {
    root: File,
    parent: Option<(PathBuf, File)>,
}

impl Sources {
    pub(crate) fn open(repo: &Repo) -> Result<Self> {
        Ok(Self {
            root: File::open(&repo.root)?,
            parent: None,
        })
    }

    fn file(&mut self, path: &Path) -> Result<Option<File>> {
        use rustix::io::Errno;
        match self.open_file(path, OFlags::RDONLY | OFlags::NONBLOCK) {
            Ok(file) => Ok(Some(file)),
            Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("read source {}", path.display())),
        }
    }

    pub(crate) fn inspect(&mut self, path: &Path) -> Result<Option<SourceStamp>> {
        let path = crate::repo::source_path(path)?;
        // A path may have been moved since the previous result was inspected.
        self.parent = None;
        // Linux can open a metadata-only descriptor even when the file is unreadable.
        #[cfg(target_os = "linux")]
        let flags = OFlags::PATH;
        #[cfg(not(target_os = "linux"))]
        let flags = OFlags::RDONLY | OFlags::NONBLOCK;
        let file = match self.open_file(&path, flags) {
            Ok(file) => file,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error).context("open source for metadata"),
        };
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "source is no longer a regular file");
        Ok(Some(stamp(&metadata)))
    }

    fn open_file(&mut self, path: &Path, access: OFlags) -> Result<File, rustix::io::Errno> {
        const FLAGS: OFlags = OFlags::CLOEXEC
            .union(OFlags::NOFOLLOW)
            .union(OFlags::NONBLOCK);
        use rustix::io::Errno;
        let parent = path.parent().ok_or(Errno::INVAL)?;
        let name = path.file_name().ok_or(Errno::INVAL)?;
        if !self
            .parent
            .as_ref()
            .is_some_and(|(cached, _)| cached == parent)
        {
            self.parent = None;
            let mut dir = None;
            for component in parent.components() {
                dir = Some(
                    openat(
                        dir.as_ref().unwrap_or(&self.root),
                        component.as_os_str(),
                        FLAGS | OFlags::RDONLY | OFlags::DIRECTORY,
                        Mode::empty(),
                    )?
                    .into(),
                );
            }
            self.parent = dir.map(|dir| (parent.to_path_buf(), dir));
        }
        let dir = self.parent.as_ref().map_or(&self.root, |(_, dir)| dir);
        openat(dir, name, FLAGS | access, Mode::empty()).map(File::from)
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct SourceStamp {
    fields: [u64; 6],
    changed: (i64, i64),
    modified: (i64, i64),
}

impl SourceStamp {
    pub(crate) fn mtime(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        chrono::DateTime::from_timestamp(self.modified.0, self.modified.1.try_into().ok()?)
    }
}

fn source_stamp(file: Option<&File>) -> Result<Option<SourceStamp>> {
    Ok(file
        .map(|file| file.metadata().map(|meta| stamp(&meta)))
        .transpose()?)
}

fn stamp(meta: &fs::Metadata) -> SourceStamp {
    SourceStamp {
        fields: [
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mode().into(),
            meta.uid().into(),
            meta.gid().into(),
        ],
        changed: (meta.ctime(), meta.ctime_nsec()),
        modified: (meta.mtime(), meta.mtime_nsec()),
    }
}

fn source_text(file: &File, metadata: &fs::Metadata, path: &Path) -> Result<Option<String>> {
    if !metadata.is_file() || metadata.len() > SOURCE_LIMIT as u64 {
        return Ok(None);
    }
    let bytes = bounded_read(file, SOURCE_LIMIT)
        .with_context(|| format!("read source {}", path.display()))?;
    Ok(String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0') && !text.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_manifest_reuses_stamps_and_checks_summary_publication() -> Result<()> {
        let summary = uuid::Uuid::new_v4();
        let ledger: Ledger = serde_json::from_value(serde_json::json!({
            "summaries": { summary.to_string(): {"sources": [], "undone": false} }
        }))?;
        let stable = || SourceStamp {
            fields: [0; 6],
            changed: (0, 1),
            modified: (0, 1),
        };
        let seen = InputObservations {
            basis: "basis".into(),
            fingerprint: None,
            observed: vec![],
            journal: vec![
                ("regular.md".into(), stable()),
                ("summary.md".into(), stable()),
                ("touched.md".into(), stable()),
            ],
        };
        let state = |stamp, summary, indexed| JournalState {
            file: SourceState {
                stamp,
                revision: Some("revision".into()),
            },
            summary,
            indexed,
        };
        let previous = || {
            BTreeMap::from([
                ("regular.md".into(), state(Some(stable()), None, true)),
                (
                    "summary.md".into(),
                    state(Some(stable()), Some(summary), false),
                ),
                ("touched.md".into(), state(None, None, true)),
            ])
        };
        let reopen = |path: &Path| {
            assert_eq!(path, Path::new("touched.md"));
            Ok(state(Some(stable()), None, true))
        };
        assert!(seen.journal_matches(&Ledger::default(), previous(), reopen)?);
        assert!(!seen.journal_matches(&ledger, previous(), reopen)?);
        Ok(())
    }

    #[test]
    fn source_manifest_rereads_only_changed_or_unreliable_files() -> Result<()> {
        let stable = || SourceStamp {
            fields: [0; 6],
            changed: (0, 1),
            modified: (0, 1),
        };
        let seen = InputObservations {
            basis: "basis".into(),
            fingerprint: None,
            journal: vec![],
            observed: vec![
                ("good.md".into(), Some(stable())),
                ("touched.md".into(), Some(stable())),
                ("new-empty.md".into(), Some(stable())),
            ],
        };
        let files = BTreeMap::from([
            (
                "good.md".into(),
                SourceState {
                    stamp: Some(stable()),
                    revision: Some("good".into()),
                },
            ),
            (
                "touched.md".into(),
                SourceState {
                    stamp: None,
                    revision: Some("same".into()),
                },
            ),
            (
                "removed-empty.md".into(),
                SourceState {
                    stamp: Some(stable()),
                    revision: None,
                },
            ),
        ]);
        let mut opened = Vec::new();
        assert!(seen.matches_manifest(files, |path| {
            opened.push(path.to_path_buf());
            Ok((path == Path::new("touched.md")).then(|| "same".into()))
        })?);
        assert_eq!(opened, [PathBuf::from("touched.md"), "new-empty.md".into()]);
        Ok(())
    }

    #[test]
    fn paths_ignore_git_ignored_files_and_symlinks_and_deduplicate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir.path())
                .status()?
                .success()
        );
        let repo = Repo::new(dir.path())?;
        fs::create_dir(dir.path().join("docs"))?;
        fs::create_dir(dir.path().join("src"))?;
        fs::write(dir.path().join(".gitignore"), "ignored.txt\n")?;
        fs::write(dir.path().join("docs/a.md"), "one\ntwo\n")?;
        fs::write(dir.path().join("docs/ignored.txt"), "ignore this")?;
        fs::write(dir.path().join("docs/binary"), b"abc\0def")?;
        fs::write(dir.path().join("src/x.rs"), "fn main() {}\n")?;
        std::os::unix::fs::symlink("a.md", dir.path().join("docs/link"))?;
        repo.configure(&["docs".into(), "docs/a.md".into(), "src".into()], true)?;
        let first = Snapshot::read(&repo)?;
        let names: BTreeSet<_> = first
            .documents
            .iter()
            .map(|doc| doc.provenance.path.as_str())
            .collect();
        assert_eq!(names, BTreeSet::from(["docs/a.md", "src/x.rs"]));
        fs::write(dir.path().join("docs/a.md"), "changed\n")?;
        fs::remove_file(dir.path().join("src/x.rs"))?;
        let second = Snapshot::read(&repo)?;
        assert_eq!(second.documents.len(), 1);
        assert_eq!(second.documents[0].text, "changed\n");
        let original = first
            .documents
            .iter()
            .find(|doc| doc.provenance.path == "docs/a.md")
            .context("missing source")?;
        assert_eq!(original.provenance.id, second.documents[0].provenance.id);
        assert_ne!(first.digest, second.digest);
        assert!(repo.configure(&["docs/link".into()], true).is_err());
        assert!(repo.configure(&["../outside".into()], true).is_err());
        Ok(())
    }
}
