use crate::documents::MatchedChunk;
use crate::microbench::{Measurement, measure, measure_with};
use crate::repo::hash;
use anyhow::{Context, Result, ensure};
use std::hint::black_box;

use super::{
    Candidate, Kind, Match, Provenance, RankKey, Sort, fusion, insert_ranked, rank_position,
};

struct Row {
    parent: String,
    chunk: String,
    score: f64,
}

fn row(index: usize) -> Row {
    let score = ((index.wrapping_mul(8191) ^ (index >> 3)) % 1024) as f64 / 1024.0;
    Row {
        parent: format!("source:{:064x}", index / 2),
        chunk: format!("chunk:{index:064x}"),
        score,
    }
}

impl Row {
    fn candidate(&self, keyword: bool) -> Candidate {
        Candidate {
            parent: self.parent.clone(),
            chunk: self.chunk.clone(),
            timestamp: None,
            visibility: None,
            score: self.score,
            similarity: (!keyword).then_some(self.score),
            bm25: keyword.then_some(-self.score),
            exact_match: keyword.then_some(false),
            boost: 0.0,
            fusion: None,
        }
    }
}

pub(crate) fn top_k(
    samples: usize,
    count: usize,
    limit: usize,
    one_per_parent: bool,
    iterations: usize,
) -> Result<Measurement> {
    let rows: Vec<_> = (0..count).map(row).collect();
    measure(samples, iterations, "candidates", count, || {
        let mut best = Vec::new();
        for row in black_box(&rows) {
            let key = RankKey {
                parent: &row.parent,
                chunk: &row.chunk,
                timestamp: None,
                score: row.score,
            };
            if let Some(position) =
                rank_position(&mut best, key, limit, Sort::Semantic, one_per_parent)
            {
                insert_ranked(&mut best, position, row.candidate(false), limit);
            }
        }
        ensure!(
            best.len() == limit,
            "benchmark returned the wrong shortlist size"
        );
        Ok(best)
    })
}

pub(crate) fn fusion(samples: usize, count: usize, iterations: usize) -> Result<Measurement> {
    let rows: Vec<_> = (0..count * 3 / 2).map(row).collect();
    measure_with(
        samples,
        iterations,
        "candidates",
        count * 2,
        || {
            (0..iterations)
                .map(|_| {
                    let semantic = rows[..count]
                        .iter()
                        .map(|row| row.candidate(false))
                        .collect();
                    let keyword = rows[count / 2..]
                        .iter()
                        .rev()
                        .map(|row| row.candidate(true))
                        .collect();
                    (semantic, keyword)
                })
                .collect::<Vec<_>>()
        },
        |batches| {
            let (semantic, keyword) = batches.pop().context("missing fusion benchmark batch")?;
            Ok(fusion::combine(black_box(semantic), black_box(keyword))
                .map(|hit| hit.score)
                .sum::<f64>())
        },
    )
}

pub(crate) fn json(samples: usize, count: usize, iterations: usize) -> Result<Measurement> {
    let text =
        ("## Publication\n\nValidate the current generation. Résumé notes include 日本語.\n\n"
            .to_owned()
            + "```rust\nlet revision = 42;\n```\n")
            .repeat(4);
    let hash = hash(text.as_bytes());
    let hits: Vec<_> = (0..count)
        .map(|i| Match {
            source: Provenance {
                id: format!("chunk:{i:064x}"),
                kind: Kind::Source,
                path: format!("docs/decisions/{i:06}.md"),
                timestamp: None,
                line_start: Some(1),
                line_end: Some(40),
                matched_chunk: Some(MatchedChunk {
                    id: format!("chunk:{i:064x}"),
                    parent_id: format!("source:{i:064x}"),
                    content_hash: hash.clone(),
                    parent_hash: hash.clone(),
                    heading_path: vec!["Publication".into()],
                    line_start: 1,
                    line_end: 40,
                    byte_start: 0,
                    byte_end: text.len(),
                }),
                entry_kind: None,
                git: None,
                metadata: Default::default(),
                visibility: None,
            },
            text: text.clone(),
            score: 0.8125,
            rank: i + 1,
            explanation: None,
            context_window: None,
        })
        .collect();
    let mut buffer = serde_json::to_vec(&hits)?;
    let bytes = buffer.len();
    measure(samples, iterations, "hits", count, || {
        buffer.clear();
        serde_json::to_writer(&mut buffer, black_box(&hits))?;
        ensure!(
            buffer.len() == bytes,
            "JSON fixture size changed during measurement"
        );
        black_box(&buffer);
        Ok(bytes)
    })
}
