use crate::documents::{SourceChanges, SourceScope};
use crate::index::{Index, ReadCache, Refresh};
use crate::model::{MODEL, SharedModel};
use crate::profile::{self, Stage, SyncKind};
use crate::repo::{Repo, source_path};
use anyhow::{Context, Result, anyhow};
use signal_hook::{
    consts::signal::{SIGINT, SIGTERM},
    flag,
};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, RecvTimeoutError},
};
use std::thread;
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
enum Scope<'a> {
    All,
    Journal,
    Source(&'a Path),
}

pub(crate) struct Signals(Vec<signal_hook::SigId>);

impl Signals {
    pub(crate) fn new(stop: &Arc<AtomicBool>) -> Result<Self> {
        let mut signals = Self(Vec::new());
        for signal in [SIGINT, SIGTERM] {
            signals.0.push(
                flag::register(signal, Arc::clone(stop)).context("register shutdown signal")?,
            );
        }
        Ok(signals)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        for id in &self.0 {
            signal_hook::low_level::unregister(*id);
        }
    }
}

pub(crate) fn foreground(repo: &Repo, source: Option<&Path>, journal: bool) -> Result<()> {
    let path = source.map(source_path).transpose()?;
    let scope = if let Some(path) = &path {
        crate::documents::scoped_config(repo, path)?;
        Scope::Source(path)
    } else {
        repo.config()?;
        if journal { Scope::Journal } else { Scope::All }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let _signals = Signals::new(&stop)?;
    match scope {
        Scope::Source(path) => eprintln!("Watching registered source {}", path.display()),
        Scope::Journal => eprintln!("Watching journal"),
        Scope::All => eprintln!("Watching registered sources and memories"),
    }
    watch(repo, &SharedModel::default(), scope, || {
        if !stop.load(Ordering::Relaxed) {
            thread::sleep(INTERVAL);
        }
        !stop.load(Ordering::Relaxed)
    });
    Ok(())
}

pub(crate) fn during_capture(
    repo: &Repo,
    model: &SharedModel,
    enabled: bool,
    capture: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !enabled || profile::ablation("NUNC_PROFILE_NO_WATCH") {
        return capture();
    }
    thread::scope(|scope| {
        let (stop, receiver) = mpsc::channel::<()>();
        let worker = thread::Builder::new()
            .name("nunc-index".into())
            .spawn_scoped(scope, move || {
                watch(repo, model, Scope::All, || {
                    receiver.recv_timeout(INTERVAL) == Err(RecvTimeoutError::Timeout)
                })
            })
            .context("start index watcher")?;

        let captured = capture();
        drop(stop);
        let stopped = worker
            .join()
            .map_err(|_| anyhow!("index watcher terminated unexpectedly"));
        captured.and(stopped)
    })
}

const QUIET: Duration = Duration::from_secs(2);
const MAX_DELAY: Duration = Duration::from_secs(6);
const BATCH_FILES: usize = 8;
const BATCH_BYTES: u64 = 128 * 1024;

struct Thresholds {
    quiet: Duration,
    max_delay: Duration,
    files: usize,
    bytes: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            quiet: QUIET,
            max_delay: MAX_DELAY,
            files: BATCH_FILES,
            bytes: BATCH_BYTES,
        }
    }
}

impl Thresholds {
    fn selected() -> Self {
        #[cfg(feature = "search-profile")]
        match std::env::var("NUNC_PROFILE_WATCH_TUNING").as_deref() {
            Ok("responsive") => {
                return Self {
                    quiet: Duration::from_secs(2),
                    max_delay: Duration::from_secs(4),
                    files: 4,
                    bytes: 64 * 1024,
                };
            }
            Ok("economy") => {
                return Self {
                    quiet: Duration::from_secs(4),
                    max_delay: Duration::from_secs(8),
                    files: 16,
                    bytes: 256 * 1024,
                };
            }
            _ => {}
        }
        Self::default()
    }
}

#[derive(Default)]
struct Schedule {
    batch: Option<Batch>,
    thresholds: Thresholds,
}

struct Batch {
    changes: SourceChanges,
    first: Instant,
    last: Instant,
}

impl Schedule {
    fn ready(&mut self, now: Instant, changes: SourceChanges) -> bool {
        if changes.files == 0 {
            self.published();
            return false;
        }
        let batch = self.batch.get_or_insert_with(|| Batch {
            changes: changes.clone(),
            first: now,
            last: now,
        });
        if batch.changes != changes {
            batch.changes = changes;
            batch.last = now;
        }
        batch.changes.files >= self.thresholds.files
            || batch.changes.bytes >= self.thresholds.bytes
            || now.duration_since(batch.last) >= self.thresholds.quiet
            || now.duration_since(batch.first) >= self.thresholds.max_delay
    }

    fn published(&mut self) {
        self.batch = None;
    }
}

fn watch(repo: &Repo, model: &SharedModel, scope: Scope<'_>, mut wait: impl FnMut() -> bool) {
    let source_scope = match scope {
        Scope::All => Some(SourceScope::Registered),
        Scope::Source(path) => Some(SourceScope::Tree(path.to_path_buf())),
        Scope::Journal => None,
    };
    let mut journal_error = None;
    let mut source_error = None;
    let mut git_source_error = None;
    let mut cache = ReadCache::default();
    let mut schedule = Schedule {
        batch: None,
        thresholds: Thresholds::selected(),
    };
    loop {
        if !matches!(scope, Scope::Source(_)) {
            let _session = profile::begin_sync(SyncKind::Journal);
            report(
                "journal",
                &mut journal_error,
                Index::for_repo(repo).and_then(|index| index.recover_journal(Some(model))),
            );
        }
        if matches!(scope, Scope::All) {
            report(
                "Git source queue",
                &mut git_source_error,
                crate::git::source_sync::publish(repo, model).map(Option::unwrap_or_default),
            );
        }
        if let Some(selection) = &source_scope {
            match repo.config() {
                Ok(config) if config.sources.is_empty() && matches!(scope, Scope::All) => {
                    schedule.published();
                    source_error = None;
                }
                config => {
                    let _session = profile::begin_sync(SyncKind::Watch);
                    report(
                        "sources",
                        &mut source_error,
                        config.and_then(|_| {
                            refresh_sources(repo, model, &mut cache, &mut schedule, selection)
                        }),
                    );
                }
            }
        }
        if !wait() {
            break;
        }
    }
}

fn report(lane: &str, last_error: &mut Option<String>, result: Result<Refresh>) {
    match result {
        Ok(report) => {
            if report.documents + report.deleted > 0 {
                eprintln!(
                    "Indexed {} chunks ({} embedded, {} deleted)",
                    report.documents, report.embedded, report.deleted
                );
            }
            *last_error = None;
        }
        Err(error) => {
            let message = format!("{error:#}");
            if last_error.as_ref() != Some(&message) {
                eprintln!("nunc: indexing pending: {message} ({lane})");
                *last_error = Some(message);
            }
        }
    }
}

fn refresh_sources(
    repo: &Repo,
    model: &SharedModel,
    cache: &mut ReadCache,
    schedule: &mut Schedule,
    selection: &SourceScope,
) -> Result<Refresh> {
    let index = Index::for_repo(repo)?;
    let changes = profile::measure(Stage::WatchProbe, || {
        index.source_watch_changes(MODEL, selection, cache)
    })?;
    let result = match changes {
        // An older projection may require a full refresh to migrate existing rows.
        None if matches!(selection, SourceScope::Registered) => {
            model.with(repo, |model| index.refresh(model, false))
        }
        None => model.with(repo, |model| index.refresh_sources(model, selection)),
        Some(changes) => {
            let immediate = changes.files > 0 && profile::ablation("NUNC_PROFILE_WATCH_IMMEDIATE");
            if !schedule.ready(Instant::now(), changes) && !immediate {
                return Ok(Refresh::default());
            }
            model.with(repo, |model| index.refresh_sources(model, selection))
        }
    };
    if result.is_ok() {
        schedule.published();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(files: usize, bytes: u64) -> SourceChanges {
        let mut changes = SourceChanges::default();
        changes.files = files;
        changes.bytes = bytes;
        changes
    }

    #[test]
    fn small_batches_wait_for_quiet_and_continuous_edits_have_a_deadline() {
        let now = Instant::now();
        let mut schedule = Schedule::default();
        assert!(!schedule.ready(now, changes(1, 10)));
        assert!(!schedule.ready(now + Duration::from_secs(1), changes(1, 11)));
        assert!(!schedule.ready(now + Duration::from_secs(2), changes(1, 12)));
        assert!(schedule.ready(now + Duration::from_secs(4), changes(1, 12)));
        schedule.published();
        for elapsed in 0..MAX_DELAY.as_secs() {
            assert!(!schedule.ready(now + Duration::from_secs(elapsed), changes(1, elapsed)));
        }
        assert!(schedule.ready(now + MAX_DELAY, changes(1, 100)));
        assert!(schedule.ready(now + MAX_DELAY + QUIET, changes(1, 200)));
        schedule.published();
        assert!(!schedule.ready(now + MAX_DELAY + QUIET, changes(1, 200)));
    }

    #[test]
    fn size_and_file_thresholds_publish_without_waiting_and_empty_observations_reset_age() {
        let now = Instant::now();
        let mut schedule = Schedule::default();
        assert!(schedule.ready(now, changes(BATCH_FILES, 0)));
        assert!(!schedule.ready(now + QUIET, changes(0, 0)));
        assert!(schedule.ready(now + QUIET, changes(1, BATCH_BYTES)));
        assert!(!schedule.ready(now + MAX_DELAY, changes(0, 0)));
        assert!(!schedule.ready(now + MAX_DELAY + QUIET, changes(1, 1)));
    }
}
