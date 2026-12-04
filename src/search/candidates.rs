use super::{
    Candidate, Filter, Mode, Options, Query, RankKey, Settings, Sort, fusion, insert_ranked,
    pipeline, rank_position, recency,
};
use crate::index::{IndexedRow, Reader};
use crate::ledger::Ledger;
use crate::profile::{self, Stage};
use crate::timeline::parse_timestamp;
use crate::vectors::cosine;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use uuid::Uuid;

enum Evidence<'a> {
    Vector(&'a [f32]),
    Keyword { bm25: Option<f64>, exact: bool },
}

pub(super) struct Scan<'a, 'options> {
    pub query: Query<'a>,
    pub vector: Option<(&'a [f32], f64)>,
    pub reference_id: Option<&'a str>,
    pub filter: &'a Filter,
    pub ledger: &'a Ledger,
    pub archives: &'a BTreeMap<Uuid, Uuid>,
    pub options: &'a Options<'options>,
    pub settings: &'a Settings,
    pub now: DateTime<Utc>,
}

pub(super) struct Shortlist {
    pub ranked: Vec<Candidate>,
    pub counts: Option<Counts>,
}

pub(super) struct Counts {
    pub ranking: pipeline::RankingCounts,
    pub source: pipeline::SourceCounts,
    pub fusion: Option<pipeline::FusionCounts>,
}

impl Scan<'_, '_> {
    pub(super) fn collect(
        self,
        reader: &Reader,
        checkpoint: &dyn Fn() -> Result<()>,
    ) -> Result<Shortlist> {
        let Self {
            query,
            vector,
            reference_id,
            filter,
            ledger,
            archives,
            options,
            settings,
            now,
        } = self;
        let one_per_parent = options.one_per_parent
            || options.max_tokens.is_some()
            || options.neighbor_window.is_some()
            || reference_id.is_some();
        let source_counts = options.explain.then(pipeline::SourceCounts::default);
        let mut counts = options
            .explain
            .then(|| pipeline::RankingCounts::new(one_per_parent));
        let hybrid = options.mode == Mode::Hybrid;
        let branch_limit = if hybrid {
            fusion::limit(options.limit)
        } else {
            options.limit
        };
        let mut semantic = Vec::new();
        let mut keyword = Vec::new();
        let keyword_scope = options.explain.then(pipeline::SourceCounts::default);
        let mut keyword_eligible = 0;
        let include = |path: &str, counts: Option<&pipeline::SourceCounts>| {
            let _filter = profile::span(Stage::SourceFilter);
            let included = filter.includes(path);
            if let Some(counts) = counts {
                counts.check(included);
            }
            included
        };
        let mut visited = 0;
        let mut visit = |row: IndexedRow<'_, '_>, evidence: Evidence<'_>| -> Result<()> {
            if visited == 0 {
                checkpoint()?;
            }
            visited = (visited + 1) % 256;
            let filter_span = profile::span(Stage::VisibilityFilter);
            let keyword_branch = matches!(evidence, Evidence::Keyword { .. });
            let counts = if hybrid && keyword_branch {
                None
            } else {
                counts.as_mut()
            };
            let parent = row.parent_id()?;
            if reference_id == Some(parent) {
                if let Some(counts) = counts {
                    counts.reference += 1;
                }
                return Ok(());
            }
            let entry = uuid::Uuid::parse_str(parent).ok();
            let visibility = if let Some(id) = entry {
                if ledger.forgotten(id) {
                    if let Some(counts) = counts {
                        counts.forgotten += 1;
                    }
                    return Ok(());
                }
                if !options.raw && ledger.hidden(archives, id) {
                    if let Some(counts) = counts {
                        counts.archived += 1;
                    }
                    return Ok(());
                }
                Some(ledger.visibility(archives, id))
            } else {
                None
            };
            let id = row.id()?;
            let timestamp = row.timestamp()?.and_then(parse_timestamp);
            if !options.time.includes(timestamp)
                || (options.neighbor_window.is_some() && timestamp.is_none())
            {
                if let Some(counts) = counts {
                    counts.temporal += 1;
                }
                return Ok(());
            }
            drop(filter_span);
            let (base, similarity, bm25, exact_match) = match evidence {
                Evidence::Vector(candidate) => {
                    let (vector, norm) = vector.context("missing query vector")?;
                    let similarity = cosine(vector, norm, candidate)?;
                    (similarity, Some(similarity), None, None)
                }
                Evidence::Keyword { bm25, exact } => {
                    // FTS5's native BM25 is negative with stronger matches.
                    let strength = bm25.map_or(0.0, |rank| (-rank).max(0.0));
                    let base = if exact { 1.0 } else { 0.0 } + strength / (1.0 + strength);
                    (base, None, bm25, Some(exact))
                }
            };
            if let Some(counts) = counts
                && !hybrid
            {
                counts.scored(parent);
            }
            if hybrid && keyword_branch {
                keyword_eligible += 1;
            }
            let boost = recency(timestamp, now, settings);
            let score = if hybrid { base } else { base + boost };
            let best = if keyword_branch {
                &mut keyword
            } else {
                &mut semantic
            };
            let key = RankKey {
                parent,
                chunk: id,
                timestamp,
                score,
            };
            if let Some(offset) = rank_position(
                best,
                key,
                branch_limit,
                if hybrid { Sort::Semantic } else { options.sort },
                !hybrid && one_per_parent,
            ) {
                insert_ranked(
                    best,
                    offset,
                    Candidate {
                        parent: parent.to_owned(),
                        chunk: id.to_owned(),
                        timestamp,
                        visibility,
                        score,
                        similarity,
                        bm25,
                        exact_match,
                        boost,
                        fusion: None,
                    },
                    branch_limit,
                );
            }
            Ok(())
        };
        // Explain must still count the complete type scope before the path filter.
        let indexed_scope = if options.explain {
            None
        } else {
            filter.indexed_scope()?
        };
        let metadata = (!options.metadata_filter.is_empty())
            .then(|| serde_json::to_string(options.metadata_filter))
            .transpose()?;
        if options.mode != Mode::Keyword {
            let _scan = profile::span(Stage::VectorScan);
            reader.scan_scoped(
                filter.kind,
                indexed_scope.as_deref(),
                metadata.as_deref(),
                |path| include(path, source_counts.as_ref()),
                |row, vector| visit(row, Evidence::Vector(vector)),
            )?;
        }
        if options.mode != Mode::Semantic {
            let _scan = profile::span(Stage::KeywordScan);
            let Query::Text(text) = query else {
                anyhow::bail!("keyword and hybrid modes require a text query")
            };
            reader.scan_keyword(
                filter.kind,
                text,
                indexed_scope.as_deref(),
                metadata.as_deref(),
                |path| {
                    let scope = if hybrid {
                        &keyword_scope
                    } else {
                        &source_counts
                    };
                    include(path, scope.as_ref())
                },
                |row, bm25, exact| visit(row, Evidence::Keyword { bm25, exact }),
            )?;
        }
        checkpoint()?;
        let mut fusion_counts = None;
        let candidates = if hybrid {
            let _fusion = profile::span(Stage::Fusion);
            fusion_counts = keyword_scope.map(|scope| {
                pipeline::FusionCounts::new(
                    branch_limit,
                    semantic.len(),
                    keyword.len(),
                    scope,
                    keyword_eligible,
                )
            });
            let mut best = Vec::new();
            for candidate in fusion::combine(semantic, keyword) {
                if let Some(counts) = &mut counts {
                    counts.scored(&candidate.parent);
                }
                let key = RankKey {
                    parent: &candidate.parent,
                    chunk: &candidate.chunk,
                    timestamp: candidate.timestamp,
                    score: candidate.score,
                };
                if let Some(offset) =
                    rank_position(&mut best, key, options.limit, options.sort, one_per_parent)
                {
                    insert_ranked(&mut best, offset, candidate, options.limit);
                }
            }
            best
        } else if options.mode == Mode::Keyword {
            keyword
        } else {
            semantic
        };
        Ok(Shortlist {
            ranked: candidates,
            counts: counts.zip(source_counts).map(|(ranking, source)| Counts {
                ranking,
                source,
                fusion: fusion_counts,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, ReadCache};
    use crate::model::MODEL;
    use crate::repo::Repo;
    use std::{cell::Cell, fs};

    #[test]
    fn cancellation_from_a_later_scan_checkpoint_reaches_the_caller() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("docs"))?;
        for offset in 0..257 {
            fs::write(
                root.join(format!("docs/{offset}.md")),
                "Candidate checkpoint fixture.",
            )?;
        }
        let repo = Repo::new(&root)?;
        repo.configure(&["docs".into()], true)?;
        let index = Index::for_test(&repo, temp.path().join("state"));
        index.refresh_keyword(true, None)?;
        let reader = index
            .read_mode(MODEL, false, true, &mut ReadCache::default())?
            .context("missing test index")?;
        let options = Options {
            mode: Mode::Keyword,
            freshness: None,
            limit: 5,
            kind: None,
            sources: &[],
            source_files: &[],
            metadata_filter: &Default::default(),
            context: Default::default(),
            sort: Sort::Semantic,
            recency_boost: None,
            explain: true,
            raw: false,
            one_per_parent: true,
            max_tokens: None,
            budget_encoding: crate::search::BudgetEncoding::Json,
            time: Default::default(),
            neighbor_window: None,
        };
        let config = repo.config()?;
        let checkpoints = Cell::new(0);
        let result = Scan {
            query: Query::Text("checkpoint"),
            vector: None,
            reference_id: None,
            filter: &Filter::new(&repo, &config.sources, &options)?,
            ledger: &Ledger::default(),
            archives: &Default::default(),
            options: &options,
            settings: &config.search,
            now: Utc::now(),
        }
        .collect(&reader, &|| {
            checkpoints.set(checkpoints.get() + 1);
            anyhow::ensure!(checkpoints.get() < 2, "cancel from the scan checkpoint");
            Ok(())
        });
        let error = result
            .err()
            .context("the scan should have been cancelled")?;
        // The SQLite row callback adds this context only when the scan is active.
        assert!(error.to_string().starts_with("inspect keyword match"));
        assert_eq!(
            error.root_cause().to_string(),
            "cancel from the scan checkpoint"
        );
        assert_eq!(checkpoints.get(), 2);
        Ok(())
    }
}
