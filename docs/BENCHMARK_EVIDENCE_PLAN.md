# Controlled evidence retrieval benchmark

## Purpose

The Sparrow comparison measured 17 queries against 16 documents. QMD vector search achieved document Recall@1 of 0.824 and nDCG@10 of 0.997, with phrase-based Evidence@5 of 0.812. The default nunc run achieved 0.618, 0.910, and 1.000 respectively. The tools differed in embeddings, chunking, ranking, and output, and the phrase labels cannot establish whether a result contained the complete answer. Treat the comparison as a reason to measure these effects independently. [Sparrow report](BENCHMARK_QMD.md)

Test four hypotheses with paired queries.

1. Document ranking and delivery of complete evidence can diverge, especially when a relevant long document contains several plausible but incomplete passages.
2. Structural and semantic boundaries can improve evidence coverage over fixed windows at the same input cap and output budget. Section or parent expansion may recover missing evidence while spending more of the budget.
3. Document length, evidence position, distractor density, and multi-part questions may change the relative performance of chunking strategies.
4. E5 and EmbeddingGemma may differ in evidence retrieval even when they receive exactly the same passages. Comparing each model at its native capacity answers a separate question.

## Corpus

Start with 32 base documents and 48 questions. Use 24 real technical documents and eight authored controls. Select actual runbooks, architecture decisions, incident write-ups, API references, and repository docs. Seed the first pool with published nunc documentation at commit `507d4db`, including the FIFO contract and the observed watcher contention investigation, and with SQLite's WAL, locking, PRAGMA, and busy timeout docs. Seek additional independently maintained technical repositories with explicit reuse terms. Exclude a candidate if the text or excerpts cannot be attributed and reused. An authored incident scenario belongs in the controlled pool. [nunc license](../LICENSE) · [SQLite copyright](https://www.sqlite.org/copyright.html)

For controls, author credible Markdown with nested headings, tables, fenced snippets, procedures, and closely related but insufficient alternatives. Create paired variants placing the same evidence near the beginning, middle, or end, with short and long versions and varied distractor density. Preserve the answer, its wording, relevant headings, and approximate surrounding bytes when testing position. Match corpus membership and size when replacing a variant, and run one variant per base document in each condition so neighbors cannot leak the answer. Record actual document length, evidence position, and distractor count, and flag questions for which these factors cannot be changed independently.

| Candidate | Pilot use | Licensing and annotation |
| --- | --- | --- |
| BEIR | Optional external validation of document metrics | The toolkit is Apache-2.0. Check rights by dataset. Standard qrels identify relevant documents without evidence offsets. [BEIR repository](https://github.com/beir-cellar/beir) |
| LoTTE | Optional document-rank comparison on search and forum questions | Relevance points to StackExchange answer IDs. Use a separately downloaded corpus only after checking originating site, post license and attribution. [LoTTE specification](https://github.com/stanford-futuredata/ColBERT/blob/main/LoTTE.md) · [Stack Overflow licensing](https://stackoverflow.com/help/licensing) |
| LongEmbed | Adapt its long-input and position methodology to original controls | Audit licensing per upstream task before reusing text or code. Its retrieval outcomes do not establish which evidence reaches the caller. [LongEmbed project](https://github.com/dwzhu-pku/LongEmbed) |
| QASPER | Optional scorer sanity check on independently annotated paragraph evidence | The dataset card lists CC BY 4.0. Verify rights for any embedded article text before redistribution. Its scientific papers and paragraph labels complement the technical Markdown spans. [Dataset card](https://huggingface.co/datasets/allenai/qasper) |

Pin the exact corpus, source revisions and licenses in a manifest. Record original URL, attribution, retrieval date, original and canonical hashes, transformation script revision, and redistribution status. Canonical documents are immutable UTF-8 with LF line endings. Assign stable document IDs independent of location and separate revision IDs by SHA-256. Detect identical bytes and near-duplicate document families before splitting. Do not ship external material without a license record.

Create 12 questions in each primary category: paraphrase, exact identifier, multi-part answer, and long procedure. Mark secondary categories separately. Reserve 12 questions for development and 36 for held-out evaluation, targeting three and nine per category respectively. Group shared sources, near-duplicates, and synthetic variants into a single split. Record realized counts. Have an independent reviewer verify question wording and answer sufficiency before examining any run. Questions should represent plausible requests and should not quote the answer except when the task genuinely requires an identifier.

## Judgments and evidence format

Use document grades `0` for irrelevant, `1` for relevant background or a partial answer, and `2` for a document that provides a complete answer or essential evidence for a multi-document answer. For every graded query distinguish exhaustively judged documents from unjudged candidates. The small pilot should review all documents for each held-out question. Every evidence span refers to an immutable revision and uses half-open UTF-8 byte offsets. Optional line numbers aid review and can be derived from bytes. Annotators record minimal sufficient spans and a short rationale kept out of indexed text. Each required evidence group can have interchangeable alternatives. An alternative may require several spans, including spans from different documents. Optional groups never affect completion.

The fixture below refers to byte ranges in the canonical string `WAL allows readers.\nWriters serialize.\n`. A returned passage covering only the first line is partial for this query.

```json
{
  "query_id": "wal-concurrency",
  "split": "test",
  "category": "multi_part",
  "query": "Can queries continue during a write, and may writers proceed concurrently?",
  "qrels": [{"doc_id": "wal-control", "revision": "v1", "grade": 2}],
  "evidence": [
    {"group": "readers", "required": true, "alternatives": [
      [{"doc_id": "wal-control", "revision": "v1", "start_byte": 0, "end_byte": 19}]
    ]},
    {"group": "writers", "required": true, "alternatives": [
      [{"doc_id": "wal-control", "revision": "v1", "start_byte": 20, "end_byte": 38}]
    ]}
  ]
}
```

Validate revision hashes, bounds, UTF-8 character boundaries, group coverage, and duplicate or conflicting judgments. Ask two annotators to label at least a quarter of the queries independently, including multi-part questions. Record agreement on document grades, span overlap and group completion on sample outputs. Adjudicate disagreements before freezing test judgments. Preserve the judged revision so feedback from later runs cannot silently change the evaluation.

## Experiments

### Controlled comparisons

Run the same canonical corpus, queries, candidate universe, and stable tie-break across cells. Disable lexical fusion, reranking, recency, and score thresholds. Score normalized vectors with exact cosine similarity. Fix the candidate cap, overlap policy and output mode within each planned pair. Record cuts rejected by the model tokenizer. No arm may silently discard a token at inference.

| Question | Cells | Constants |
| --- | --- | --- |
| Effect of boundaries | Fixed windows, Markdown structural, semantic splitting | Pinned E5, shared passage cap measured with prefix, no overlap for the primary comparison, identical ranking and output. Semantic splits use a frozen boundary decision rule and the same E5 encoder. |
| Effect of delivering context | Chunk, section, parent | Reuse the same ranked chunk list. Count the context actually emitted. Report both identical top K and equal output budgets. |
| Effect of the model | E5 and EmbeddingGemma crossed with fixed-window and structural chunks | Generate chunks once using a shared cap validated by both tokenizers. Preserve source bytes, rankings' tie-break, and evidence format. Use each model's documented task prompts. |
| Length and placement | Paired document variants and matched distractor levels | Hold query wording, answer contents and corpus identities constant. Report interactions by question category and position. |
| Model capacity | Shared-cap comparison and separately labeled native-capacity comparison | Document the chunking and cutoff changes in the native-capacity run. Treat the result as a joint setting effect. |

The first adapter uses the project's pinned E5 revision `614241f622f53c4eeff9890bdc4f31cfecc418b3`, unquantized ONNX, 384 dimensions, masked mean pooling and L2 normalization for scoring. Preserve `query: ` and `passage: ` prefixes and the 512-token input cap including special tokens. Check representative scores and rank ties against the nunc executable. The secondary adapter pins an EmbeddingGemma revision, tokenizer, runtime and weight artifact once access and terms are in place. Its advertised context is 2,048 tokens and default output is 768 dimensions. Use the published search-query and document prompts with title `none` for the controlled test, and verify pooling, output and normalization against the publisher's reference. Record actual precision, quantization, tokenizer, truncation behavior, prompts, pooling, dimensions, license and digests for every adapter. Treat quantization as a separate experiment. Keep additional models in the benchmark harness. [E5 model card](https://huggingface.co/intfloat/multilingual-e5-small) · [EmbeddingGemma model card](https://huggingface.co/google/embeddinggemma-300m)

### Native workflows

Report separate nunc and QMD runs with their built-in models, chunking, ranking, and output options. Pin versions, artifact hashes, CLI arguments, configurations, model cache state and setup scripts. Include semantic-only configurations and label mixed retrieval modes separately when run. Map every hit to the canonical path, revision and bytes through reported provenance or a unique exact match within the reported document. An ambiguous or altered excerpt stays unattributed. Native runs characterize the user-visible workflows and do not isolate causality. Reuse the existing `benchmarks/retrieval` runner layout, pairing logic and report style where they fit. Add span scoring and keep Sparrow's historical phrase results separately labeled.

## Metrics and validity

- Report document Recall, MRR and nDCG at K of 1, 5, and 10. Deduplicate documents by first hit for document ranking. Report grades and any incomplete judgment coverage.
- For evidence metrics, cap the ranked list by returned hits. Verify source identity and byte equality, then intersect the union of delivered ranges with the union of annotated acceptable evidence. Report evidence byte precision as credited unique bytes divided by unique attributed source bytes plus unattributed passage bytes. Also report attribution coverage and duplicate passage bytes. Repeated passages consume budget and ranks without increasing evidence credit.
- Report group recall as the mean fraction of required groups fully covered and Complete@K as the fraction of queries with every required group covered. Cover each span of at least one alternative to satisfy a group. Also report mean partial byte coverage within groups using the best-covered alternative per group so valid alternatives do not inflate its denominator. Keep optional evidence separate. Include human-reviewed samples of partial, complete and unattributed outputs.
- Evaluate both the raw top K and fixed output budgets of 500, 1,000 and 2,000 tokens. Pin one common evaluation tokenizer, revision and special-token policy. Count the fully rendered payload including headings, labels, provenance and duplicate text. Append whole attributed passages in rank order. For a last passage that does not fit, use the largest line-aligned prefix that fits, update its range, then stop. Apply the same rendering and packing to all controlled arms. Also report native output token counts and opt-in behavior separately. An application estimate is insufficient for the budget test. Report overruns as failed budget cases.
- Report paired absolute scores and deltas, per-category counts, paired 95% bootstrap intervals over query families with a published seed, and sensitivity to excluding synthetic controls. Keep test questions sealed until the harness and configurations are frozen. For repeated queries on paired variants, resample each family together. Treat small or noisy differences as inconclusive. Check near-duplicate and source leakage, pretraining exposure risk on public technical texts, and potential bias from the overlap between annotation and structural divisions.
- Record index-build and query times, chunk counts and size distribution, input truncation, output token counts, runtime and peak RSS where measured. Separate model startup and cold and warm runs. These figures provide context for quality comparisons. Record hardware, runtime threads, OS, tool revisions, configuration, corpus and label hashes, seeds and raw run manifests. Publish scored examples and actual outputs only where licenses and privacy allow.

## Implementation sequence

| Priority | Follow-up | Pilot estimate |
| --- | --- | --- |
| 1 | Build a pinned corpus manifest and annotation guide. Vet licenses, generate variants, double-label a sample and freeze the split. | 3–5 person-days |
| 2 | Implement the span scorer and shared renderer. Test Unicode byte boundaries, repeated chunks, ambiguous snippets, alternative and cross-document evidence, and exact budget edges. | 2–3 person-days |
| 3 | Implement the pinned E5 runner, verify native parity on a fixture, and run the boundary and context cells. | 2–3 person-days |
| 4 | Add the EmbeddingGemma adapter, validate its reference behavior, and run model and position comparisons. | 1–2 person-days after access |
| 5 | Run native QMD and nunc, publish paired quality and cost measurements, and identify changes supported by the observed data. | 1–2 person-days |

The pilot design is the deliverable for [#44](https://github.com/rjtg/nunc-mens/issues/44). Corpus construction, model setup, and retrieval measurements belong to the follow-ups above.
