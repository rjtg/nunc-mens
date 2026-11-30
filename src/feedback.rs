use crate::documents::{Kind, reference_source};
use crate::fs::{atomic_write, effective_uid, lockfile, private_dir, read_regular, sync_dir};
use crate::index::{Index, ReadCache};
use crate::ledger::Guard;
use crate::model::MODEL;
use crate::repo::{Repo, hash, source_path};
use crate::search::Results;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const FILE: &str = "runs.json";
const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    pub case: Option<String>,
    pub category: String,
    pub limit: usize,
    pub source_filters: usize,
    pub metadata_filters: usize,
    pub time_filtered: bool,
    pub kind: Option<String>,
    pub budget_tokens: Option<u32>,
    pub raw: bool,
    pub example: bool,
}

pub(crate) fn slug(value: &str) -> Result<String, String> {
    if (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        Ok(value.to_owned())
    } else {
        Err("use 1–64 ASCII letters, digits, hyphens or underscores".into())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Dataset {
    version: u8,
    runs: Vec<Run>,
}

impl Default for Dataset {
    fn default() -> Self {
        Self {
            version: 1,
            runs: Vec::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Run {
    query_id: Uuid,
    mode: String,
    model_revision: Option<String>,
    model: Option<String>,
    index_digest: String,
    index_current: bool,
    elapsed_ms: u64,
    recorded_at_ms: i64,
    parameters: Parameters,
    results: Vec<Hit>,
    judgments: BTreeMap<String, Judgment>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Hit {
    parent_id: String,
    chunk_id: String,
    revision: String,
    rank: usize,
    score: f64,
    kind: Kind,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Judgment {
    Relevant,
    NotRelevant,
}

struct Store {
    dir: PathBuf,
    _lock: File,
}

impl Store {
    fn open(repo: &Repo, create: bool) -> Result<Option<Self>> {
        let state = repo.state()?;
        let dir = state.join("feedback");
        if create {
            fs::create_dir_all(state.parent().context("missing state parent")?)?;
        } else if !dir.try_exists()? {
            return Ok(None);
        }
        private_dir(&state)?;
        private_dir(&dir)?;
        let lock = lockfile(&dir.join("feedback.lock"))?;
        lock.lock().context("lock feedback store")?;
        Ok(Some(Self { dir, _lock: lock }))
    }

    fn read(&self) -> Result<Dataset> {
        let path = self.dir.join(FILE);
        match fs::symlink_metadata(&path) {
            Ok(meta) => ensure!(
                meta.is_file() && meta.uid() == effective_uid() && meta.mode() & 0o077 == 0,
                "unsafe feedback file"
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Dataset::default()),
            Err(err) => return Err(err).context("inspect feedback file"),
        }
        let data: Dataset = serde_json::from_slice(&read_regular(&path, LIMIT)?)
            .context("invalid feedback data; use nunc feedback clear --yes to discard it")?;
        ensure!(data.version == 1, "unsupported feedback export version");
        Ok(data)
    }

    fn save(&self, data: &Dataset) -> Result<()> {
        let bytes = serde_json::to_vec(data)?;
        ensure!(
            bytes.len() <= LIMIT,
            "feedback is full; export and clear it before recording more"
        );
        atomic_write(&self.dir.join(FILE), &bytes, true)
    }
}

pub(crate) fn record(
    repo: &Repo,
    results: &Results,
    parameters: Parameters,
    elapsed_ms: u64,
) -> Result<Uuid> {
    let store = Store::open(repo, true)?.context("feedback store was not created")?;
    let mut dataset = store.read()?;
    let query_id = Uuid::new_v4();
    let vector = results.mode_used != "keyword";
    let results_info = results
        .results
        .iter()
        .map(|result| {
            let chunk = result
                .source
                .matched_chunk
                .as_ref()
                .context("search result lost its chunk provenance")?;
            Ok(Hit {
                parent_id: chunk.parent_id.clone(),
                chunk_id: chunk.id.clone(),
                revision: chunk.parent_hash.clone(),
                rank: result.rank,
                score: result.score,
                kind: result.source.kind,
            })
        })
        .collect::<Result<_>>()?;
    dataset.runs.push(Run {
        query_id,
        mode: results.mode_used.into(),
        model_revision: vector.then(|| MODEL.revision.into()),
        model: vector.then(|| MODEL.id.into()),
        index_digest: results.index_digest.clone(),
        index_current: results.warnings.is_empty(),
        elapsed_ms,
        recorded_at_ms: chrono::Utc::now().timestamp_millis(),
        parameters,
        results: results_info,
        judgments: BTreeMap::new(),
    });
    store.save(&dataset)?;
    Ok(query_id)
}

pub(crate) fn label(repo: &Repo, id: Uuid, result: &str, judgment: Judgment) -> Result<()> {
    let guard = Guard::acquire(repo, false)?;
    let store = Store::open(repo, false)?.context("unknown feedback query ID")?;
    let mut dataset = store.read()?;
    let run = dataset
        .runs
        .iter_mut()
        .find(|run| run.query_id == id)
        .context("unknown feedback query ID")?;
    let mut matches = run
        .results
        .iter()
        .filter(|hit| hit.chunk_id == result || hit.parent_id == result);
    let hit = matches
        .next()
        .context("result ID was not returned in this run")?;
    ensure!(
        matches.next().is_none(),
        "result ID is ambiguous; supply a matched chunk ID"
    );
    match hit.kind {
        Kind::Memory => {
            let entry = guard
                .ledger
                .read_entry(repo, Uuid::parse_str(&hit.parent_id)?)
                .context("feedback result is unavailable or forgotten")?;
            ensure!(
                hash(entry.body.as_bytes()) == hit.revision,
                "feedback result has changed; run a new search"
            );
        }
        Kind::Source => {
            let index = Index::for_repo(repo)?;
            let reader = index
                .read_mode(MODEL, false, false, &mut ReadCache::default())?
                .context("index is absent; run a new search")?;
            let (source, _) = reader
                .chunk(&hit.chunk_id, |row| row.document())
                .context("feedback source is stale; run a new search")?;
            let path = source_path(Path::new(&source.path))?;
            ensure!(
                repo.config()?
                    .sources
                    .iter()
                    .any(|root| path.starts_with(root)),
                "feedback source is no longer registered"
            );
            let current =
                reference_source(repo, &path)?.context("feedback source is unavailable")?;
            ensure!(
                current.hash == hit.revision,
                "feedback source has changed; run a new search"
            );
        }
    }
    run.judgments.insert(hit.chunk_id.clone(), judgment);
    store.save(&dataset)
}

pub(crate) fn export(repo: &Repo, out: &mut impl std::io::Write) -> Result<()> {
    let data = match Store::open(repo, false)? {
        Some(store) => store.read()?,
        None => Dataset::default(),
    };
    serde_json::to_writer(&mut *out, &data)?;
    writeln!(out)?;
    Ok(())
}

pub(crate) fn clear(repo: &Repo) -> Result<()> {
    if let Some(store) = Store::open(repo, false)? {
        match fs::remove_file(store.dir.join(FILE)) {
            Ok(()) => sync_dir(&store.dir)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
            Err(err) => return Err(err).context("clear feedback data"),
        }
    }
    Ok(())
}
