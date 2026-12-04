//! Timing and experiment switches for the benchmark build.

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Repository,
    SearchSetup,
    ModelLoad,
    EmbedQuery,
    IndexRead,
    SourceFilter,
    VisibilityFilter,
    VectorScan,
    KeywordScan,
    Fusion,
    Context,
    Freshness,
    Format,
    LedgerLockWait,
    LedgerLockHold,
    IndexLockWait,
    IndexLockHold,
    WatchProbe,
    SyncPrepare,
    SyncChunk,
    SyncEmbedding,
    SyncCommit,
}

#[derive(Clone, Copy)]
pub(crate) enum SyncKind {
    Watch,
    Reindex,
    Source,
    GitSource,
    Journal,
}

pub(crate) fn ablation(variable: &str) -> bool {
    #[cfg(feature = "search-profile")]
    {
        std::env::var_os(variable).as_deref() == Some("1".as_ref())
            && std::env::var_os("NUNC_SEARCH_PROFILE").as_deref() == Some("1".as_ref())
    }
    #[cfg(not(feature = "search-profile"))]
    {
        let _ = variable;
        false
    }
}

pub(crate) struct Lock {
    _file: std::fs::File,
    _hold: Timing,
}

impl Lock {
    pub(crate) fn acquire(
        file: std::fs::File,
        exclusive: bool,
        wait: Stage,
        hold: Stage,
    ) -> std::io::Result<Self> {
        measure(wait, || {
            if exclusive {
                file.lock()
            } else {
                file.lock_shared()
            }
        })?;
        Ok(Self {
            _file: file,
            _hold: span(hold),
        })
    }
}

#[cfg(feature = "search-profile")]
mod enabled {
    use super::{Stage, SyncKind};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::io::{self, Write};
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    impl Stage {
        const ALL: [Stage; 22] = [
            Self::Repository,
            Self::SearchSetup,
            Self::ModelLoad,
            Self::EmbedQuery,
            Self::IndexRead,
            Self::SourceFilter,
            Self::VisibilityFilter,
            Self::VectorScan,
            Self::KeywordScan,
            Self::Fusion,
            Self::Context,
            Self::Freshness,
            Self::Format,
            Self::LedgerLockWait,
            Self::LedgerLockHold,
            Self::IndexLockWait,
            Self::IndexLockHold,
            Self::WatchProbe,
            Self::SyncPrepare,
            Self::SyncChunk,
            Self::SyncEmbedding,
            Self::SyncCommit,
        ];

        fn name(self) -> &'static str {
            match self {
                Self::Repository => "repository",
                Self::SearchSetup => "search_setup",
                Self::ModelLoad => "model_load",
                Self::EmbedQuery => "embed_query",
                Self::IndexRead => "index_read",
                Self::SourceFilter => "source_filter",
                Self::VisibilityFilter => "visibility_filter",
                Self::VectorScan => "vector_scan",
                Self::KeywordScan => "keyword_scan",
                Self::Fusion => "fusion",
                Self::Context => "context",
                Self::Freshness => "freshness",
                Self::Format => "format",
                Self::LedgerLockWait => "ledger_lock_wait",
                Self::LedgerLockHold => "ledger_lock_hold",
                Self::IndexLockWait => "index_lock_wait",
                Self::IndexLockHold => "index_lock_hold",
                Self::WatchProbe => "watch_probe",
                Self::SyncPrepare => "sync_prepare",
                Self::SyncChunk => "sync_chunk",
                Self::SyncEmbedding => "sync_embedding",
                Self::SyncCommit => "sync_commit",
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Sample {
        nanoseconds: u128,
        calls: usize,
        window: Option<(Instant, Instant)>,
    }

    thread_local! {
        static ACTIVE: Cell<bool> = const { Cell::new(false) };
        static SYNC_ACTIVE: Cell<bool> = const { Cell::new(false) };
        static CACHE: Cell<Option<(bool, bool)>> = const { Cell::new(None) };
        static SAMPLES: RefCell<[Sample; Stage::ALL.len()]> = const {
            RefCell::new([Sample { nanoseconds: 0, calls: 0, window: None }; Stage::ALL.len()])
        };
    }

    pub(crate) struct Session(Instant);

    pub(crate) struct SyncSession {
        elapsed: Session,
        kind: SyncKind,
        started_ns: u128,
    }

    fn start() -> Option<Session> {
        if std::env::var_os("NUNC_SEARCH_PROFILE").as_deref() != Some("1".as_ref()) {
            return None;
        }
        ACTIVE.set(true);
        Some(Session(Instant::now()))
    }

    pub(crate) fn begin() -> Option<SearchSession> {
        start().map(SearchSession)
    }

    pub(crate) fn begin_sync(kind: SyncKind) -> Option<SyncSession> {
        start().map(|elapsed| {
            SYNC_ACTIVE.set(true);
            SyncSession {
                elapsed,
                kind,
                started_ns: wall_time_ns(),
            }
        })
    }

    fn wall_time_ns() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    }

    pub(crate) fn query_cache(hit: bool, cacheable: bool) {
        if ACTIVE.get() {
            CACHE.set(Some((hit, cacheable)));
        }
    }

    impl Session {
        fn finish(&self) -> BTreeMap<&'static str, u128> {
            ACTIVE.set(false);
            let total = self.0.elapsed().as_nanos();
            SAMPLES.with_borrow_mut(|samples| {
                let mut report = BTreeMap::new();
                for stage in Stage::ALL {
                    let sample = &mut samples[stage as usize];
                    if sample.calls != 0 {
                        report.insert(stage.name(), sample.nanoseconds);
                        sample.calls = 0;
                        sample.nanoseconds = 0;
                    }
                }
                report.insert("cli", total);
                report
            })
        }
    }

    pub(crate) struct SearchSession(Session);

    impl Drop for SearchSession {
        fn drop(&mut self) {
            let report = self.0.finish();
            let mut err = io::stderr().lock();
            if let Ok(json) = serde_json::to_string(&report) {
                let _ = writeln!(err, "nunc-profile {json}");
            }
            if let Some((hit, cacheable)) = CACHE.take() {
                let _ = writeln!(
                    err,
                    "nunc-cache {{\"hit\":{hit},\"cacheable\":{cacheable}}}"
                );
            }
        }
    }

    impl Drop for SyncSession {
        fn drop(&mut self) {
            SYNC_ACTIVE.set(false);
            let kind = match self.kind {
                SyncKind::Watch => "watch",
                SyncKind::Reindex => "reindex",
                SyncKind::Source => "source",
                SyncKind::GitSource => "git-source",
                SyncKind::Journal => "journal",
            };
            let report = serde_json::json!({
                "kind": kind,
                "started_ns": self.started_ns,
                "stage_windows_ns": self.stage_windows(),
                "stages_ns": self.elapsed.finish(),
            });
            let _ = writeln!(io::stderr().lock(), "nunc-sync {report}");
        }
    }

    impl SyncSession {
        fn stage_windows(&self) -> BTreeMap<&'static str, [u128; 2]> {
            SAMPLES.with_borrow_mut(|samples| {
                Stage::ALL
                    .into_iter()
                    .filter_map(|stage| {
                        let (start, end) = samples[stage as usize].window.take()?;
                        let offset =
                            |instant: Instant| instant.duration_since(self.elapsed.0).as_nanos();
                        Some((stage.name(), [offset(start), offset(end)]))
                    })
                    .collect()
            })
        }
    }

    pub(crate) type Timing = Option<Span>;

    pub(crate) struct Span(Stage, Instant);

    pub(crate) fn span(stage: Stage) -> Option<Span> {
        ACTIVE.get().then(|| Span(stage, Instant::now()))
    }

    impl Drop for Span {
        fn drop(&mut self) {
            let end = Instant::now();
            let elapsed = end.duration_since(self.1).as_nanos();
            SAMPLES.with_borrow_mut(|samples| {
                let sample = &mut samples[self.0 as usize];
                sample.nanoseconds += elapsed;
                sample.calls += 1;
                if SYNC_ACTIVE.get() {
                    let start = sample.window.map_or(self.1, |(start, _)| start.min(self.1));
                    sample.window = Some((start, end));
                }
            });
        }
    }
}

#[cfg(feature = "search-profile")]
pub(crate) use enabled::{Timing, begin, begin_sync, query_cache, span};

#[cfg(not(feature = "search-profile"))]
pub(crate) struct Disabled;
#[cfg(not(feature = "search-profile"))]
impl Drop for Disabled {
    fn drop(&mut self) {}
}
#[cfg(not(feature = "search-profile"))]
pub(crate) fn begin() -> Disabled {
    Disabled
}
#[cfg(not(feature = "search-profile"))]
pub(crate) fn begin_sync(_: SyncKind) -> Disabled {
    Disabled
}
#[cfg(not(feature = "search-profile"))]
type Timing = Disabled;
#[cfg(not(feature = "search-profile"))]
pub(crate) fn span(_: Stage) -> Disabled {
    Disabled
}

#[cfg(not(feature = "search-profile"))]
pub(crate) fn query_cache(_: bool, _: bool) {}

pub(crate) fn measure<T>(stage: Stage, f: impl FnOnce() -> T) -> T {
    let _span = span(stage);
    f()
}
