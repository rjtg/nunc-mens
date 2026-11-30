use crate::index::Refresh;
use crate::watch::Signals;
use anyhow::{Result, ensure};
use std::io::{self, IsTerminal, Write};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
pub(crate) enum Phase {
    Preparing,
    Discovering,
    Reading(&'static str, usize, usize),
    Chunking(usize, usize),
    Embedding(usize, usize),
    Saving,
}

impl Phase {
    fn render(self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Preparing => write!(out, "Preparing index and model"),
            Self::Discovering => write!(out, "Discovering entries and sources"),
            Self::Reading(kind, done, total) => write!(out, "Reading {kind} {done}/{total}"),
            Self::Chunking(done, total) => {
                write!(out, "Chunking and storing entries {done}/{total}")
            }
            Self::Embedding(done, batch) => write!(
                out,
                "Embedding batch of {batch} chunks ({done} embedded so far)"
            ),
            Self::Saving => write!(out, "Finalizing SQLite index"),
        }
    }
}

pub(crate) struct Progress {
    phase: Mutex<Phase>,
    interrupted: Arc<AtomicBool>,
}

pub(crate) fn step(progress: Option<&Progress>, phase: Phase) -> Result<()> {
    if let Some(progress) = progress {
        ensure!(
            !progress.interrupted.load(Ordering::Relaxed),
            "reindex interrupted"
        );
        if let Ok(mut current) = progress.phase.lock() {
            *current = phase;
        }
    }
    Ok(())
}

pub(crate) fn run(
    suppressed: bool,
    operation: impl FnOnce(Option<&Progress>) -> Result<Refresh>,
) -> Result<Refresh> {
    if suppressed || !io::stderr().is_terminal() || std::env::var_os("CI").is_some() {
        return operation(None);
    }
    let started = Instant::now();
    let progress = Progress {
        phase: Mutex::new(Phase::Preparing),
        interrupted: Arc::new(AtomicBool::new(false)),
    };
    let _signals = Signals::new(&progress.interrupted)?;
    let result = thread::scope(|scope| {
        let (stop, receiver) = mpsc::channel::<()>();
        let phase = &progress.phase;
        thread::Builder::new()
            .name("nunc-progress".into())
            .spawn_scoped(scope, move || {
                for tick in (0..4).cycle() {
                    if let Ok(phase) = phase.lock().map(|phase| *phase) {
                        let mut stderr = io::stderr().lock();
                        let _ = render(&mut stderr, phase, started.elapsed(), tick);
                        let _ = stderr.flush();
                    }
                    if receiver.recv_timeout(TICK) != Err(mpsc::RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            })?;
        let result = operation(Some(&progress));
        drop(stop);
        result
    });
    let mut stderr = io::stderr().lock();
    let _ = write!(stderr, "\r\x1b[2K");
    match &result {
        Ok(report) => {
            let _ = writeln!(
                stderr,
                "Indexed {} chunks in {:.1}s ({} embedded, {} reused, {} unchanged, {} skipped, {} deleted, 0 failed)",
                report.documents,
                started.elapsed().as_secs_f64(),
                report.embedded,
                report.reused,
                report.unchanged,
                report.skipped,
                report.deleted,
            );
        }
        Err(_) => {
            let _ = writeln!(
                stderr,
                "Reindex stopped after {:.1}s",
                started.elapsed().as_secs_f64()
            );
        }
    }
    result
}

fn render(out: &mut impl Write, phase: Phase, elapsed: Duration, tick: usize) -> io::Result<()> {
    write!(out, "\r\x1b[2K{} ", ["-", "\\", "|", "/"][tick])?;
    phase.render(out)?;
    write!(out, "  {:.1}s", elapsed.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_known_and_unknown_totals_without_a_percentage() -> Result<()> {
        let mut out = Vec::new();
        render(&mut out, Phase::Discovering, Duration::from_secs(2), 0)?;
        render(
            &mut out,
            Phase::Reading("sources", 2, 4),
            Duration::from_secs(2),
            1,
        )?;
        let text = String::from_utf8(out)?;
        assert!(text.contains("Discovering entries and sources  2.0s"));
        assert!(text.contains("Reading sources 2/4"));
        assert!(!text.contains('%'));
        Ok(())
    }
}
