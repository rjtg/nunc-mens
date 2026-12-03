use crate::documents::{Kind, SourceStamp, Sources};
use crate::index::{IndexedObservation, Reader};
use crate::repo::Repo;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

use super::Match;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    UnchangedMetadata,
    PossiblyStale,
    Missing,
    Unavailable,
}

#[derive(Serialize)]
pub(crate) struct Freshness {
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    indexed_mtime: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_mtime: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    indexed_at: Option<String>,
}

pub(crate) type Report = BTreeMap<String, Freshness>;

pub(super) fn indexed<'a>(
    reader: &Reader,
    hits: &'a [Match],
) -> BTreeMap<&'a str, Option<IndexedObservation>> {
    let mut sources = hits
        .iter()
        .filter(|hit| hit.source.kind == Kind::Source)
        .peekable();
    if sources.peek().is_none() {
        return BTreeMap::new();
    }
    let available = reader.has_source_observations().unwrap_or(false);
    let mut observations = BTreeMap::new();
    for hit in sources {
        observations
            .entry(hit.source.path.as_str())
            .or_insert_with(|| {
                if available {
                    let parent = hit
                        .source
                        .matched_chunk
                        .as_ref()
                        .map_or(hit.source.id.as_str(), |chunk| chunk.parent_id.as_str());
                    reader.source_observation(parent).ok().flatten()
                } else {
                    None
                }
            });
    }
    observations
}

pub(super) fn inspect(
    repo: &Repo,
    indexed: BTreeMap<&str, Option<IndexedObservation>>,
    checkpoint: &dyn Fn() -> Result<()>,
) -> Result<Report> {
    let mut sources = Sources::open(repo);
    indexed
        .into_iter()
        .map(|(path, indexed)| {
            checkpoint()?;
            let current = sources
                .as_mut()
                .ok()
                .and_then(|sources| sources.inspect(Path::new(path)).ok());
            let old = indexed.as_ref().and_then(|indexed| indexed.stamp.as_ref());
            let status = match (&current, old) {
                (Some(Some(current)), Some(old)) if current == old => Status::UnchangedMetadata,
                (Some(Some(_)), Some(_)) => Status::PossiblyStale,
                (Some(None), _) => Status::Missing,
                _ => Status::Unavailable,
            };
            Ok((
                path.to_owned(),
                Freshness {
                    status,
                    indexed_mtime: old.and_then(SourceStamp::mtime),
                    current_mtime: current.flatten().as_ref().and_then(SourceStamp::mtime),
                    indexed_at: indexed.map(|indexed| indexed.indexed_at),
                },
            ))
        })
        .collect()
}

pub(super) fn warning(report: &Report) -> Option<String> {
    let count = report
        .values()
        .filter(|hit| hit.status != Status::UnchangedMetadata)
        .count();
    (count != 0).then(|| format!(
        "{count} returned source paths may be stale or unavailable. Inspect source_freshness or run nunc sync."
    ))
}

impl Freshness {
    pub(crate) fn write(&self, out: &mut impl Write, path: &str) -> io::Result<()> {
        let label = match self.status {
            Status::UnchangedMetadata => "unchanged metadata",
            Status::PossiblyStale => "possibly stale",
            Status::Missing => "missing",
            Status::Unavailable => "unavailable",
        };
        write!(out, "  {path:?}: {label}")?;
        if let Some(time) = self.indexed_mtime {
            write!(out, ", indexed source mtime {}", time.to_rfc3339())?;
        }
        if let Some(time) = self.current_mtime {
            write!(out, ", current source mtime {}", time.to_rfc3339())?;
        }
        if let Some(time) = &self.indexed_at {
            write!(out, ", indexed at {time}")?;
        }
        writeln!(out)
    }
}
