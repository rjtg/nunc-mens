use super::{Group, Item, Report, find};
use crate::documents::reference_source;
use crate::forget;
use crate::ledger::{ForgetPlan, Guard, Ledger};
use crate::repo::{Repo, hash, source_path};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use uuid::Uuid;

pub(crate) fn interactive(
    repo: &Repo,
    id: Option<&str>,
    threshold: f64,
    limit: usize,
    exact: bool,
    raw: bool,
) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "interactive duplicate review requires terminals on stdin and stderr"
    );
    run(
        repo,
        id,
        raw,
        || find(repo, id, threshold, limit, exact, raw),
        &mut io::stdin().lock(),
        &mut io::stderr().lock(),
    )
}

fn run(
    repo: &Repo,
    selected: Option<&str>,
    raw: bool,
    mut report: impl FnMut() -> Result<Report>,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<()> {
    let mut skipped = BTreeSet::new();
    let mut warnings = BTreeSet::new();
    'refresh: loop {
        let report = report()?;
        for warning in report.warnings {
            if warnings.insert(warning.clone()) {
                writeln!(out, "nunc: {warning}")?;
            }
        }
        for group in report.groups {
            if skipped.contains(&group.id) {
                continue;
            }
            match review(repo, &group, raw, input, out) {
                Ok(Outcome::Stop) => return Ok(()),
                Ok(Outcome::Skip) => {
                    skipped.insert(group.id);
                }
                Ok(Outcome::Forgot(id)) => {
                    writeln!(out, "Forgot {id}. Refreshing duplicate groups.")?;
                    if selected.is_some_and(|key| Uuid::parse_str(key).ok() == Some(id)) {
                        return Ok(());
                    }
                    continue 'refresh;
                }
                Err(error) => {
                    writeln!(out, "nunc: duplicate review could not proceed: {error:#}")?;
                    skipped.insert(group.id);
                    continue 'refresh;
                }
            }
        }
        writeln!(out, "No more duplicate groups to review.")?;
        return Ok(());
    }
}

enum Outcome {
    Stop,
    Skip,
    Forgot(Uuid),
}

struct Viewed {
    text: String,
    revision: String,
}

fn read(repo: &Repo, ledger: &Ledger, item: &Item, raw: bool) -> Result<Viewed> {
    let view = if let Ok(id) = Uuid::parse_str(&item.id) {
        let entry = ledger.read_entry(repo, id)?;
        ensure!(
            item.timestamp.as_deref() == Some(entry.metadata.timestamp.to_rfc3339().as_str())
                && item.entry_kind == Some(entry.metadata.kind),
            "provenance changed since discovery for {id}"
        );
        let archives = ledger.archives()?;
        ensure!(
            raw || !ledger.hidden(&archives, id),
            "entry {id} is now hidden"
        );
        let revision = hash(&serde_json::to_vec(&(
            &entry.metadata,
            &entry.body,
            ledger.visibility(&archives, id),
        ))?);
        Viewed {
            text: entry.body,
            revision,
        }
    } else {
        let path = source_path(Path::new(&item.path))?;
        ensure!(
            repo.config()?
                .sources
                .iter()
                .any(|root| path.starts_with(root)),
            "source is no longer registered"
        );
        let doc = reference_source(repo, &path)?.context("source is no longer available")?;
        Viewed {
            text: doc.text,
            revision: doc.hash,
        }
    };
    ensure!(
        item.content_hash.as_deref() == Some(hash(view.text.as_bytes()).as_str()),
        "content changed since discovery for {}",
        item.id
    );
    Ok(view)
}

fn review(
    repo: &Repo,
    group: &Group,
    raw: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<Outcome> {
    let entries: Vec<_> = std::iter::once(&group.reference)
        .chain(group.members.iter().map(|member| &member.item))
        .collect();
    let mut revisions = Vec::with_capacity(entries.len());
    writeln!(out, "\n{} duplicate group", group.detection)?;
    for (position, item) in entries.iter().enumerate() {
        let view = {
            let guard = Guard::acquire(repo, false)?;
            read(repo, &guard.ledger, item, raw)?
        };
        let label = if position == 0 {
            "recommended KEEP"
        } else {
            "candidate"
        };
        writeln!(out, "\n{}  {label}  {}", position + 1, visible(&item.id))?;
        writeln!(
            out,
            "   {}  {}",
            visible(&item.path),
            visible(item.timestamp.as_deref().unwrap_or("undated"))
        )?;
        if let Some(kind) = item.entry_kind {
            writeln!(out, "   {kind:?}")?;
        }
        if let Some(member) = position
            .checked_sub(1)
            .and_then(|index| group.members.get(index))
        {
            writeln!(
                out,
                "   {} {} match, similarity {:.4}",
                member.relation_to_reference, member.scope, member.similarity
            )?;
            if let Some(identical) = member.byte_identical {
                writeln!(
                    out,
                    "   {}",
                    if identical {
                        "Byte-identical"
                    } else {
                        "Whitespace-normalized match"
                    }
                )?;
            }
            if let Some(chunk) = &member.item.chunk {
                writeln!(
                    out,
                    "   Matched lines {}–{}",
                    chunk.line_start, chunk.line_end
                )?;
            }
            if let Some(chunk) = &member.reference_chunk {
                writeln!(
                    out,
                    "   Reference lines {}–{}",
                    chunk.line_start, chunk.line_end
                )?;
            }
        }
        if !page(&view.text, input, out)? {
            return Ok(Outcome::Stop);
        }
        revisions.push(view.revision);
    }
    let Some(choice) = prompt(
        input,
        out,
        "[Enter] Skip, [k] Keep both, [forget NUMBER] Select entry, [q] Quit: ",
    )?
    else {
        return Ok(Outcome::Stop);
    };
    if choice == "q" {
        return Ok(Outcome::Stop);
    }
    if matches!(choice.as_str(), "" | "s" | "k") {
        return Ok(Outcome::Skip);
    }
    let target = choice
        .strip_prefix("forget ")
        .and_then(|index| index.parse::<usize>().ok())
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| entries.get(index))
        .and_then(|item| Uuid::parse_str(&item.id).ok())
        .context("select a numbered memory with 'forget NUMBER'; source files are read-only")?;
    let plan = {
        let guard = Guard::acquire(repo, false)?;
        checked_plan(repo, &guard.ledger, &entries, &revisions, target, raw)?
    };
    write!(
        out,
        "{}",
        forget::format_plan(&plan, "confirmation required")
    )?;
    let phrase = format!("forget {target}");
    if prompt(input, out, &format!("Type '{phrase}' to confirm: "))?.as_deref()
        != Some(phrase.as_str())
    {
        writeln!(out, "Forget cancelled.")?;
        return Ok(Outcome::Stop);
    }
    let mut guard = Guard::acquire(repo, true)?;
    ensure!(
        checked_plan(repo, &guard.ledger, &entries, &revisions, target, raw)? == plan,
        "forget dependencies changed during review; inspect the group again"
    );
    forget::commit(repo, &mut guard, &plan)?;
    Ok(Outcome::Forgot(target))
}

fn checked_plan(
    repo: &Repo,
    ledger: &Ledger,
    entries: &[&Item],
    revisions: &[String],
    target: Uuid,
    raw: bool,
) -> Result<ForgetPlan> {
    for (item, previous) in entries.iter().zip(revisions) {
        ensure!(
            read(repo, ledger, item, raw)?.revision == *previous,
            "entry changed during review; inspect the group again"
        );
    }
    ledger.forget_plan(repo, &[target])
}

fn prompt(input: &mut impl BufRead, out: &mut impl Write, label: &str) -> Result<Option<String>> {
    write!(out, "{label}")?;
    out.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.ends_with('\n').then(|| line.trim().to_owned()))
}

fn visible(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

fn page(text: &str, input: &mut impl BufRead, out: &mut impl Write) -> Result<bool> {
    let mut chars = text.chars().peekable();
    let mut buffer = String::new();
    let mut lines = 0;
    while let Some(ch) = chars.next() {
        match ch {
            '\n' => {
                buffer.push(ch);
                lines += 1;
            }
            '\t' => buffer.push(ch),
            ch if ch.is_control() => buffer.extend(ch.escape_default()),
            ch => buffer.push(ch),
        }
        if chars.peek().is_some() && (lines >= 20 || buffer.len() >= 2048) {
            write!(out, "{buffer}")?;
            if !buffer.ends_with('\n') {
                writeln!(out)?;
            }
            if prompt(input, out, "[Enter] More, [q] Quit: ")?.as_deref() != Some("") {
                return Ok(false);
            }
            buffer.clear();
            lines = 0;
        }
    }
    writeln!(out, "{buffer}")?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entries::{self, ContextFields};
    use std::{collections::BTreeMap, fs};

    const NOTE: &str = "Decision to use SQLite because the project stores durable notes. SQLite provides a persistent index for retrieval while leaving Markdown as the durable source of truth. A disposable index can be rebuilt after a checkout change or an interrupted index refresh. Last detail: review the complete note before selecting it.";

    fn capture(repo: &Repo) -> Result<entries::Receipt> {
        entries::persist(repo, NOTE, ContextFields::default())
    }

    fn scripted(repo: &Repo, raw: bool, script: &str) -> Result<String> {
        let mut out = Vec::new();
        run(
            repo,
            None,
            raw,
            || find(repo, None, 0.9, 10, true, raw),
            &mut script.as_bytes(),
            &mut out,
        )?;
        Ok(String::from_utf8(out)?)
    }

    #[test]
    fn skip_k_and_eof_preserve_both_entries() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = Repo::new(temp.path())?;
        let a = capture(&repo)?;
        let b = capture(&repo)?;
        let report = find(&repo, None, 0.9, 10, true, false)?;
        let target = &report.groups[0].members[0].item.id;
        for script in [
            "\n",
            "k\n",
            "q\n",
            "forget 2\n",
            "forget 2\n\n",
            &format!("forget 2\nforget {target}"),
        ] {
            let output = scripted(&repo, false, script)?;
            assert!(output.contains(NOTE));
            assert!(a.path.is_file() && b.path.is_file());
        }
        Ok(())
    }

    #[test]
    fn confirmed_reference_can_be_forgotten_and_group_is_reloaded() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = Repo::new(temp.path())?;
        let captures = [capture(&repo)?, capture(&repo)?, capture(&repo)?];
        let report = find(&repo, None, 0.9, 10, true, false)?;
        let target = Uuid::parse_str(&report.groups[0].reference_id)?;
        let output = scripted(&repo, false, &format!("forget 1\nforget {target}\nq\n"))?;
        let latest = output
            .split_once("Refreshing duplicate groups.")
            .context("missing refresh")?
            .1;
        assert!(latest.contains("exact duplicate group"));
        assert!(!latest.contains(&target.to_string()));
        assert!(Ledger::read(&repo)?.forgotten(target));
        for receipt in captures {
            assert_eq!(receipt.path.exists(), receipt.id != target);
        }
        Ok(())
    }

    #[test]
    fn dependency_warning_and_no_cascade_reuse_the_existing_plan() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = Repo::new(temp.path())?;
        let source = capture(&repo)?;
        let kept = capture(&repo)?;
        let mut guard = Guard::acquire(&repo, true)?;
        let summary = guard.apply(&[source.id], &BTreeMap::new(), "summary survives")?;
        let plan = guard.ledger.forget_plan(&repo, &[source.id])?;
        drop(guard);
        let report = find(&repo, None, 0.9, 10, true, true)?;
        let position = if report.groups[0].reference_id == source.id.to_string() {
            1
        } else {
            2
        };
        let output = scripted(
            &repo,
            true,
            &format!("forget {position}\nforget {}\n", source.id),
        )?;
        assert!(output.contains(&forget::format_plan(&plan, "confirmation required")));
        assert!(!source.path.exists());
        assert!(kept.path.is_file());
        assert_eq!(
            Ledger::read(&repo)?
                .read_entry(&repo, summary.summary_id)?
                .body,
            "summary survives"
        );
        Ok(())
    }

    #[test]
    fn changed_content_in_snapshot_blocks_a_later_confirmation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = Repo::new(temp.path())?;
        let target = capture(&repo)?;
        let other = capture(&repo)?;
        let report = find(&repo, None, 0.9, 10, true, false)?;
        let group = &report.groups[0];
        let entries = [&group.reference, &group.members[0].item];
        let ledger = Ledger::read(&repo)?;
        let revisions = entries
            .iter()
            .map(|item| Ok(read(&repo, &ledger, item, false)?.revision))
            .collect::<Result<Vec<_>>>()?;
        assert!(checked_plan(&repo, &ledger, &entries, &revisions, target.id, false).is_ok());
        let original = fs::read_to_string(&other.path)?;
        fs::write(&other.path, format!("{original}\nnew evidence"))?;
        assert!(checked_plan(&repo, &ledger, &entries, &revisions, target.id, false).is_err());
        assert!(target.path.is_file() && other.path.is_file());
        Ok(())
    }

    #[test]
    fn pager_escapes_terminal_controls_and_displays_late_content() -> Result<()> {
        let text = format!("{}\u{1b}[2Jtail\n", "line\n".repeat(20));
        let mut out = Vec::new();
        assert!(page(&text, &mut b"\n".as_slice(), &mut out)?);
        let output = String::from_utf8(out)?;
        assert!(output.contains("[Enter] More"));
        assert!(output.contains("\\u{1b}[2Jtail"));
        assert!(!output.contains('\u{1b}'));
        Ok(())
    }
}
