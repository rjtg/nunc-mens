use crate::index::Index;
use crate::ledger::{ForgetPlan, Guard};
use crate::repo::Repo;
use anyhow::{Context, Result};

pub(crate) const WARNING: &str = "Surviving summaries, Git history, backups, and storage remnants may still contain this information.";

pub(crate) fn commit(repo: &Repo, guard: &mut Guard<'_>, plan: &ForgetPlan) -> Result<()> {
    guard.forget(plan)?;
    Index::for_repo(repo)?
        .purge(guard.forgotten_ids())
        .context("forget committed; retry forget or run nunc reindex --full to clean the index")
}

pub(crate) fn format_plan(plan: &ForgetPlan, status: &str) -> String {
    let mut out = format!("Forget {status}\n");
    for id in &plan.targets {
        out.push_str(&format!("  {id}\n"));
    }
    for id in &plan.already_forgotten {
        out.push_str(&format!("  {id} already forgotten\n"));
    }
    for dep in &plan.dependencies {
        let kind = if dep.direct { "direct" } else { "transitive" };
        out.push_str(&format!(
            "  affected summary {} ({kind} dependency)\n",
            dep.summary_id
        ));
    }
    out.push_str(WARNING);
    out.push('\n');
    out
}
