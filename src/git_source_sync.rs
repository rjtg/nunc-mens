use crate::documents::SourceScope;
use crate::fs::{
    atomic_write, atomic_write_mode, lockfile, missing, private_dir, read_regular, sync_dir,
};
use crate::index::{Index, Refresh};
use crate::ledger::Guard;
use crate::model::SharedModel;
use crate::repo::{Repo, source_path};
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use super::{
    Hook, bounded, diff_paths, git, local_hook_parent, managed_hook_status, managed_script,
    named_hook_path, quoted_executable, read_paths, resolve, valid_sha,
};

const MAX_PENDING: usize = 128;
const MAX_QUEUE_BYTES: usize = 64 * 1024;
const MAX_REWRITE_BYTES: usize = 256 * 1024;
const MAX_SCOPE_PATHS: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
pub(crate) enum Event {
    #[value(name = "post-commit")]
    Commit,
    #[value(name = "post-merge")]
    Merge,
    #[value(name = "post-checkout")]
    Checkout,
    #[value(name = "post-rewrite")]
    Rewrite,
}

impl Event {
    pub(crate) const ALL: [Self; 4] = [Self::Commit, Self::Merge, Self::Checkout, Self::Rewrite];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Commit => "post-commit",
            Self::Merge => "post-merge",
            Self::Checkout => "post-checkout",
            Self::Rewrite => "post-rewrite",
        }
    }
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
enum Request {
    Commit(String),
    Tree(String),
    Between(String, String),
    Registered,
}

impl Request {
    fn paths(&self, repo: &Repo) -> Result<Vec<PathBuf>> {
        match self {
            Self::Commit(commit) => {
                let mut cmd = git(repo)?;
                cmd.args(["show", "-s", "--format=%P", commit, "--"]);
                let (parents, clipped) = bounded(cmd, 16 * 1024)?;
                ensure!(!clipped, "too many commit parents");
                match std::str::from_utf8(&parents)?.split_whitespace().next() {
                    Some(parent) => diff_paths(repo, &[parent, commit]),
                    None => Self::Tree(commit.clone()).paths(repo),
                }
            }
            Self::Tree(commit) => {
                let mut cmd = git(repo)?;
                cmd.args(["ls-tree", "-r", "--name-only", "-z", commit, "--"]);
                read_paths(cmd)
            }
            Self::Between(before, after) => diff_paths(repo, &[before, after]),
            Self::Registered => unreachable!("registered reconciliation has no Git diff"),
        }
    }

    fn valid(&self) -> bool {
        match self {
            Self::Commit(sha) | Self::Tree(sha) => valid_sha(sha),
            Self::Between(before, after) => valid_sha(before) && valid_sha(after),
            Self::Registered => true,
        }
    }
}

fn transition(before: &str, after: &str) -> Result<Request> {
    ensure!(
        valid_sha(before) && valid_sha(after),
        "expected Git object IDs"
    );
    Ok(
        if before == after || after.bytes().all(|byte| byte == b'0') {
            Request::Registered
        } else if before.bytes().all(|byte| byte == b'0') {
            Request::Tree(after.into())
        } else {
            Request::Between(before.into(), after.into())
        },
    )
}

fn requests(
    repo: &Repo,
    event: Event,
    args: &[String],
    mut input: impl Read,
) -> Result<Vec<Request>> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let request = match (event, args.as_slice()) {
        (Event::Commit, []) => Request::Commit(resolve(repo, "HEAD")?),
        (Event::Checkout, [before, after, "1"]) => transition(before, after)?,
        // Git does not report the selected paths in this mode.
        (Event::Checkout, [_, _, "0"]) | (Event::Merge, ["1"]) => Request::Registered,
        (Event::Merge, ["0"]) => {
            let head = resolve(repo, "HEAD")?;
            match resolve(repo, "ORIG_HEAD") {
                Ok(previous) => transition(&previous, &head)?,
                Err(_) => Request::Registered,
            }
        }
        (Event::Rewrite, ["amend" | "rebase"]) => {
            let mut mappings = Vec::new();
            input
                .by_ref()
                .take(MAX_REWRITE_BYTES as u64 + 1)
                .read_to_end(&mut mappings)?;
            if mappings.len() > MAX_REWRITE_BYTES {
                io::copy(&mut input, &mut io::sink())?;
                return Ok(vec![Request::Registered]);
            }
            let mut updates = Vec::new();
            for line in std::str::from_utf8(&mappings)?.lines() {
                let mut fields = line.split_whitespace();
                let old = fields.next().context("missing rewritten commit")?;
                let new = fields.next().context("missing replacement commit")?;
                updates.push(transition(old, new)?);
            }
            return Ok(updates);
        }
        _ => bail!("unexpected arguments for {}", event.name()),
    };
    Ok(vec![request])
}

#[derive(Deserialize, Serialize)]
struct Pending {
    generation: Uuid,
    requests: BTreeSet<Request>,
}

impl Pending {
    fn read(path: &Path) -> Result<Option<Self>> {
        let bytes = match read_regular(path, MAX_QUEUE_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let pending: Self =
            serde_json::from_slice(&bytes).context("read queued Git source sync")?;
        ensure!(
            pending.requests.len() <= MAX_PENDING && pending.requests.iter().all(Request::valid),
            "invalid queued Git source sync"
        );
        Ok(Some(pending))
    }

    fn scope(&self, repo: &Repo) -> Result<SourceScope> {
        let config = repo.config()?;
        let mut selected = BTreeSet::new();
        if config.sources.is_empty() {
            return Ok(SourceScope::Files(selected));
        }
        if self.requests.contains(&Request::Registered) {
            return Ok(SourceScope::Registered);
        }
        for request in &self.requests {
            let Ok(paths) = request.paths(repo) else {
                // History may have been pruned or the path list exceeded its bound.
                return Ok(SourceScope::Registered);
            };
            selected.extend(
                paths
                    .into_iter()
                    .filter_map(|path| source_path(&path).ok())
                    .filter(|path| config.sources.iter().any(|root| path.starts_with(root))),
            );
            if selected.len() > MAX_SCOPE_PATHS {
                return Ok(SourceScope::Registered);
            }
        }
        Ok(SourceScope::Files(selected))
    }
}

fn runtime(repo: &Repo) -> PathBuf {
    repo.local().join("search-runtime")
}

pub(crate) fn enqueue(repo: &Repo, event: Event, args: &[String], input: impl Read) -> Result<()> {
    ensure!(repo.git, "Git source hooks require a Git worktree");
    let requests = requests(repo, event, args, input)?;
    if requests.is_empty() {
        return Ok(());
    }
    repo.prepare()?;
    let dir = runtime(repo);
    private_dir(&dir)?;
    let path = dir.join("source-sync.json");
    let lock = lockfile(&dir.join("source-sync.lock"))?;
    lock.lock()?;
    let mut pending = Pending::read(&path)?.map_or_else(BTreeSet::new, |queue| queue.requests);
    pending.extend(requests);
    if pending.len() > MAX_PENDING || pending.contains(&Request::Registered) {
        pending = [Request::Registered].into();
    }
    atomic_write(
        &path,
        &serde_json::to_vec(&Pending {
            generation: Uuid::new_v4(),
            requests: pending,
        })?,
        true,
    )
}

pub(crate) fn publish(repo: &Repo, model: &SharedModel) -> Result<Option<Refresh>> {
    if !repo.git {
        return Ok(None);
    }
    let dir = runtime(repo);
    match fs::symlink_metadata(&dir) {
        Ok(_) => {
            private_dir(&repo.local())?;
            private_dir(&dir)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("inspect Git source queue directory"),
    }
    let path = dir.join("source-sync.json");
    let Some(pending) = Pending::read(&path)? else {
        return Ok(None);
    };
    let _profile = crate::profile::begin_sync(crate::profile::SyncKind::GitSource);
    let scope = pending.scope(repo)?;
    let report = match &scope {
        SourceScope::Files(paths) if paths.is_empty() => Refresh::default(),
        _ => {
            let index = Index::for_repo(repo)?;
            model.with(repo, |model| index.refresh_sources(model, &scope))?
        }
    };
    complete(&dir, &path, pending.generation)?;
    Ok(Some(report))
}

fn complete(dir: &Path, path: &Path, generation: Uuid) -> Result<()> {
    let lock = lockfile(&dir.join("source-sync.lock"))?;
    lock.lock()?;
    if Pending::read(path)?.is_some_and(|queue| queue.generation == generation) {
        fs::remove_file(path)?;
        sync_dir(dir)?;
    }
    Ok(())
}

pub(crate) fn hooks(
    repo: &Repo,
    events: Vec<Event>,
    install: Option<bool>,
) -> Result<Vec<(Event, Hook, PathBuf)>> {
    let events: BTreeSet<_> = if events.is_empty() {
        Event::ALL.into()
    } else {
        events.into_iter().collect()
    };
    let _guard = install.map(|_| Guard::acquire(repo, true)).transpose()?;
    let spec = |event: Event| -> Result<_> {
        let path = named_hook_path(repo, event.name())?;
        let label = format!("source {}", event.name());
        let status = managed_hook_status(repo, &path, &label)?;
        Ok((event, label, status, path))
    };
    let selected = events
        .iter()
        .copied()
        .map(spec)
        .collect::<Result<Vec<_>>>()?;
    if let Some(install) = install {
        for (event, _, status, path) in &selected {
            local_hook_parent(repo, path)?;
            ensure!(
                *status != Hook::Existing,
                "preserving existing hook at {}. Chain nunc git enqueue-source-sync {} explicitly",
                path.display(),
                event.name()
            );
        }
        let executable = install.then(quoted_executable).transpose()?;
        for (event, label, status, path) in &selected {
            match (&executable, status) {
                (Some(executable), Hook::Absent) => {
                    let name = event.name();
                    let body = format!(
                        "unset NUNC_REPO_ROOT\nif ! {executable} git enqueue-source-sync {name} \"$@\" >&2; then\n    printf '%s\\n' 'nunc source sync could not be queued' >&2\nfi\nexit 0\n"
                    );
                    atomic_write_mode(path, &managed_script(repo, label, &body), false, 0o700)?;
                }
                (None, Hook::Managed) => {
                    // Recheck because editors and hook managers do not take nunc's lock.
                    ensure!(
                        managed_hook_status(repo, path, label)? == Hook::Managed,
                        "hook changed during uninstall: {}",
                        path.display()
                    );
                    fs::remove_file(path)?;
                    sync_dir(path.parent().context("missing Git hook directory")?)?;
                }
                _ => {}
            }
        }
    }
    events
        .into_iter()
        .map(|event| spec(event).map(|(event, _, status, path)| (event, status, path)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn acknowledgements_preserve_new_requests_and_overflow_broadens_scope() -> Result<()> {
        let temp = tempfile::tempdir()?;
        ensure!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(temp.path())
                .status()?
                .success(),
            "initialize test repository"
        );
        let repo = Repo::new(temp.path())?;
        let write = |first: u32, last: u32| -> Result<()> {
            let maps: String = (first..last)
                .map(|id| format!("{id:040x} {:040x}\n", id + 1))
                .collect();
            enqueue(&repo, Event::Rewrite, &["rebase".into()], maps.as_bytes())
        };
        write(1, 2)?;
        let dir = runtime(&repo);
        let path = dir.join("source-sync.json");
        let old = Pending::read(&path)?.context("missing initial Git queue")?;
        std::thread::scope(|scope| -> Result<()> {
            let left = scope.spawn(|| write(2, 3));
            let right = scope.spawn(|| write(3, 4));
            left.join()
                .map_err(|_| anyhow::anyhow!("first enqueue failed"))??;
            right
                .join()
                .map_err(|_| anyhow::anyhow!("second enqueue failed"))??;
            Ok(())
        })?;
        complete(&dir, &path, old.generation)?;
        let current = Pending::read(&path)?.context("concurrent Git work was lost")?;
        assert_eq!(current.requests.len(), 3);
        write(4, 140)?;
        let broad = Pending::read(&path)?.context("missing coalesced request")?;
        assert!(broad.requests.len() == 1 && broad.requests.contains(&Request::Registered));
        complete(&dir, &path, broad.generation)?;
        assert!(Pending::read(&path)?.is_none());
        Ok(())
    }
}
