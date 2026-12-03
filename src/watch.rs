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
use std::time::Duration;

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
    capture: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if profile::ablation("NUNC_PROFILE_NO_WATCH") {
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

fn watch(repo: &Repo, model: &SharedModel, scope: Scope<'_>, mut wait: impl FnMut() -> bool) {
    let mut last_error = None;
    let mut cache = ReadCache::default();
    loop {
        let result = {
            let _session = profile::begin_sync(SyncKind::Watch);
            refresh_if_needed(repo, model, &mut cache, scope)
        };
        match result {
            Ok(Some(Refresh {
                documents,
                embedded,
                deleted,
                ..
            })) => {
                if documents + deleted > 0 || last_error.is_some() {
                    eprintln!(
                        "Indexed {documents} chunks ({embedded} embedded, {deleted} deleted)"
                    );
                }
                last_error = None;
            }
            Ok(None) => {
                last_error = None;
            }
            Err(error) => {
                let message = format!("{error:#}");
                if last_error.as_ref() != Some(&message) {
                    eprintln!("nunc: indexing pending: {message}");
                    last_error = Some(message);
                }
            }
        }
        if !wait() {
            break;
        }
    }
}

fn refresh_if_needed(
    repo: &Repo,
    model: &SharedModel,
    cache: &mut ReadCache,
    scope: Scope<'_>,
) -> Result<Option<Refresh>> {
    let index = Index::for_repo(repo)?;
    let source = match scope {
        Scope::All => None,
        Scope::Source(path) => Some(path),
        Scope::Journal => {
            let report = index.recover_journal(Some(model))?;
            return Ok((report.documents + report.deleted > 0).then_some(report));
        }
    };
    // Missing and legacy indexes use the usual reconciliation path, as do probe
    // errors. Refresh retains responsibility for migrations and diagnostics.
    let current = profile::measure(Stage::WatchProbe, || match source {
        Some(scope) => index.scoped_watch_is_current(MODEL, scope, cache),
        None => index.watch_is_current(MODEL, cache),
    });
    if current.unwrap_or(false) {
        return Ok(None);
    }
    model
        .with(repo, |model| match source {
            Some(scope) => index.refresh_scoped(model, scope),
            None => index.refresh(model, false),
        })
        .map(Some)
}
