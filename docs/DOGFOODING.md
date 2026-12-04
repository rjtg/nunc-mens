# Development dogfooding

The executable ran from the working tree against a temporary Git repository. Its Markdown, index, and model cache lived outside this checkout. The evidence below uses sanitized examples and keeps conversation entries out of Git.

## Direct capture and the switch to FIFO

- Phase D made the executable usable. From a nested fixture directory, `nunc init` initialized the Git root. A multiline development decision piped to `nunc log --stdin --tag architecture` created one Markdown file. A byte comparison passed, including the blank line and omitted final LF. The metadata ID matched the filename and the tag was present. The fixture had no embedding model.
- Phase E passed `cargo test --locked --offline` with three unit tests and three executable tests. The FIFO tests delivered six simultaneous CLI records alongside raw frames, compared exact bodies, and exercised a forced exit, stale-session fallback and restart.
- The ongoing conversation journal began in the same fixture immediately after the request for progressive adoption arrived. The already verified direct CLI imported the original goal as a labeled bootstrap summary, a SQLite architecture decision, diagnostics and checkout recovery findings, and milestone notes. Then `nunc serve --boundary conversation-dev` published the FIFO. Subsequent conversation entries used `nunc write --stdin`; the client returned `Queued for FIFO delivery`, and the files were separately verified. The opening message, the visible progressive-adoption request, and two visible assistant messages were copied verbatim. The earlier implementation request and other progress were labeled summaries. The thread reader returned only a truncated assistant view, so active conversation notes were captured explicitly.

## Initial index and semantic adoption

- With a separate empty cache, `nunc search --json "transactional recovery"` exited 1, printed the model download command on stderr, and produced no JSON. The FIFO stayed usable.
- The first `nunc models download` hit sandbox DNS restrictions. The same explicit command with network permission downloaded the pinned 470,268,510-byte ONNX file and four tokenizer/config files, validated a real query embedding, and published the cache. Capture remained independent of the transfer.
- `nunc reindex` printed `Indexed 15 documents (15 embedded, 0 deleted)`. `nunc doctor` reported current. A Python SQLite query confirmed all 15 memory vectors were 1,536 bytes (384 little-endian floats).
- `nunc search --json --type memory --limit 3 QUERY` was used immediately to retrieve earlier development context. Each returned empty warnings.

| Query | Observed result |
| --- | --- |
| Why keep the search database disposable while retaining original notes? | The desired SQLite decision was at rank 3, score 0.8433. The broad wording ranked a different note about Markdown first. |
| Which persistence engine holds rebuildable dense representations while Markdown remains authoritative? | The same SQLite decision was at rank 1, score 0.8183. |
| Why were the model files initially unreachable and how was setup resumed? | The sandbox DNS failure and approved retry were at rank 1, score 0.8408. |
| How should an agent build a habit of using this tool before the project is finished? | The progressive-adoption user message was at rank 1, score 0.8361. |
| What keeps simultaneous senders from mixing bytes on the pipe? | The cooperative FIFO-writer milestone was at rank 1, score 0.8053, before implementing further server changes. |

The rank-three result was a useful reminder that cosine ranking is approximate and broad queries can favor nearby decisions. A more specific paraphrase recovered the intended record without changing the ranking algorithm. The opt-in executable test also passed using a German query against an English note, with separate source-filter and JSON provenance assertions.

While logging one development finding, a command used the implementation checkout instead of the fixture. I moved the generated runtime directory out of the checkout, re-sent the note through the fixture FIFO, and pinned subsequent operations to the fixture working directory.

## Watching, recovery and rebuild

A real FIFO repro kept a raw writer open with an unfinished frame, then invoked `nunc write`. The previous parser combined the abandoned bytes with the next note because it had not observed EOF. Session version 2 added a client-start control line and a byte that breaks an unfinished delimiter. Regression tests cover both the parser and two real pipe writers. Repeating the repro against the current server reported the expected incomplete-frame diagnostic, then saved only the new note. Its Markdown body matched byte-for-byte, including a blank line and missing final LF, and its metadata UUID matched the filename.

- Installed the watcher in the development loop with `nunc serve --boundary development-watch --source docs --source src`. The fixture used copies of the implementation's architecture document and vector codec, plus two disposable source fixtures.
- The SQLite architecture query returned both kinds in a combined search. Applying `--type memory --limit 5` found the original decision at rank 2 among newer conversation entries. Applying `--type source --source docs` put the architecture document at rank 1 with lines 1–14. `nunc search --json --source src/vectors.rs --limit 1 "How are 32-bit embeddings represented byte by byte in storage?"` returned the actual vector codec, lines 1–44.
- Edited `docs/lease.md` to three lines and removed `src/retired.rs`. The watcher reported `Indexed 31 documents (1 embedded, 1 deleted)`. `nunc search --json --source docs/lease.md --source src/retired.rs "How long do credentials keep working after a key rollover?"` returned exactly one source, the changed `docs/lease.md` at lines 1–3, with the new text and empty warnings.
- SIGTERM removed the FIFO and session. `nunc write --stdin` returned a durable file receipt while stopped, with exact bytes checked separately. The next cached search reported a stale index. Search with an empty cache exited 1 without producing JSON.
- Restarted with `nunc serve` and recovered both registered source directories. `nunc reindex --full` reported `Indexed 32 documents (32 embedded, 0 deleted)`. The original SQLite decision retained its ID and rank 2 with no freshness warnings. `nunc doctor` reported 32 current documents. The restarted server shut down cleanly.
- Both later user status questions and their immediate assistant replies were captured verbatim via the FIFO. Other development commentary was recorded as labeled summaries or structured milestone entries. The watcher indexed the final handoff summary after it was sent through the FIFO and its persisted bytes were verified. The first technical request remains a labeled bootstrap summary.

## Verification

Executed on Linux x86-64 with Rust 1.98.1.

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --all-targets -- -D warnings` | Passed |
| `cargo test` | 10 library tests and 5 executable tests passed. The 2 real-model tests were opt-in. |
| `NUNC_TEST_MODEL_CACHE=<prepared-cache> cargo test --locked --offline --test cli -- --ignored --test-threads=1` | Both tests passed in 43.44 s with the explicitly downloaded E5 model. They verified multilingual retrieval and watcher updates, deletion and restart. |
| `cargo build --locked --offline` | Passed and produced the binary used for the final conversation-fixture run. |
| `git diff --check` | Passed |

The Rust LSP intermittently timed out and returned an older diagnostic after the underlying code was fixed. Cargo compilation, lint and tests checked the current source. The default watcher polls and the search performs a linear scan. Platform behavior was exercised on Linux x86-64. The rest of the supported ONNX build matrix is documented in the README.

## M5–M9 development loop

- Before editing, the installed binary recorded the new milestone request as a labeled summary in the isolated conversation fixture. A semantic search for why the database is disposable retrieved the earlier authoritative-Markdown decision at rank 2. Baseline tests passed 15 cases.
- The compiled milestone binary accepted a real development note with nested headings for durability and ranking. `nunc reindex` upgraded its schema-1 database and reported 67 chunks with 66 embeddings. `nunc search --type memory --context section --explain --json --limit 2 "How does archival survive a process dying mid-publication?"` returned **Reliability milestones / Crash recovery**, beginning at body line 5, at rank 1. Cosine and final score were both 0.845357 with default recency disabled. A second paraphrase recovered the same section at rank 1.
- `nunc write --check-duplicates` reported a whitespace-normalized exact match for a repeated development note and persisted the new entry anyway. `nunc duplicates --exact --json --limit 2` showed the two different entry IDs as an entry-level match at 1.0. During schema migration the semantic check reported the incompatible legacy index while exact detection and capture kept working.
- The opt-in real-model suite first passed all three tests in 178.34 s. It exercised multilingual retrieval, automatic source edits/deletions and restart, and the combined chunk, explanation, duplicate and memory lifecycle test. The combined test used a 0.86 cutoff to find a paraphrase at chunk scope and a stricter 0.96 cutoff to screen a distinct revision. A high similarity remains an advisory signal.

### Chunking benchmark

Four labeled queries ran against the repository's pre-milestone architecture, CLI, FIFO, and implementation plan Markdown copied from commit `ac0abe6` to an isolated Git worktree. Each strategy rebuilt from scratch with the same cached multilingual E5 model and a 160-token budget. The semantic boundary threshold was 0.80. A hit counted when its path and heading ancestry matched the label. Query wall times include model initialization and the freshness check. Other verification ran on the machine during part of the measurement, so the wall times are descriptive.

| Strategy | Chunks | Index bytes | Full rebuild | Median query | Expected ranks | Recall@5 | MRR@5 |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| Structural | 63 | 356,352 | 25.454 s | 8.283 s | 1, miss, 5, 1 | 0.75 | 0.55 |
| Semantic | 63 | 356,352 | 26.595 s | 5.516 s | 1, miss, 5, 1 | 0.75 | 0.55 |

The questions covered FIFO serialization, the distinction between durable Markdown and the vector cache, program-readable provenance, and milestones that run without a model. Both strategies missed the expected architecture heading on the second query. These measurements support retaining structural chunking as the default for this release. Chunk context keeps the response focused on the ranked passage. Switching to section or parent context changes returned text while preserving the ranked passage.

This benchmark measured two `nunc` configurations. The comparison with QMD is tracked separately in [issue #8](https://github.com/rjtg/nunc-mens/issues/8).

### Git and durable lifecycle

The separate benchmark worktree also verified history import, hook capture and sync. With no hook installed, `nunc git import --all --dry-run` reported one commit and `nunc git import --all` saved it. After `nunc git hook install`, a normal Git commit captured the decision to keep archive relationships durable. `nunc git sync` reported `2 selected, 0 saved, 2 existing, 0 forgotten`. A paraphrased query found the hook-captured commit at rank 1 with its original committer timestamp and `choice.md` path.

Destructive tests used disposable fixture notes. The test suite covers all three summary input modes, stale revision rejection, nested archival, competing apply calls, idempotent retries, a simulated interrupted ledger publication, and logical forget recovery. A staged summary remained invisible until a retry committed its ledger association. The unrelated fixture note remained present.


A separate executable run found both logged candidate IDs with `nunc consolidate candidates … --json`, committed an inline summary, and checked that normal search hid the originals while raw search returned their archive target. The dry run reported the dependent summary. Explicit forget and a full rebuild removed the selected disposable memory, retained the other entries, and showed the forgotten-source marker without changing the summary bytes.

After an incremental refresh of the conversation fixture, `nunc duplicates --threshold 0.88 --limit 5 --json` reported one exact pair and four entry-level semantic pairs with cosine scores 0.9885, 0.9788, 0.9745 and 0.9702. The results were advisory and no note was suppressed or removed.

### Final checks

- `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and `git diff --check` passed. The default suite passed 28 tests, 14 library and 14 executable tests. The three real-model tests are opt-in.
- `NUNC_TEST_MODEL_CACHE=<prepared-cache> cargo test --locked --offline --test cli -- --ignored --test-threads=1` passed all three earlier in the final verification pass. After adding a simulated interruption with stale SQLite rows still present, the expanded `real_context_explanations_duplicates_and_lifecycle` test passed separately in 120.53 s. The additional default tests verified concurrent forget, actual hook re-execution after forgetting a commit, sanitized bounded diffs, and migration of the default local ignore file.
- The Rust LSP intermittently returned stale responses or timed out for touched files. Targeted Cargo builds and the full checks above verified the current source. Runtime results were observed on Linux x86-64.

## Index health and repair

In an isolated Git worktree, the built binary logged a real implementation decision about reusing chunk identity and staged SQLite publication. After indexing with the cached model, a fixture removed one chunk row directly from SQLite. `nunc repair --dry-run --json` reported exactly one `MISSING_CHUNK` finding and left the index bytes unchanged. `nunc repair --json` rebuilt the index, and a repeat reported no work. A paraphrased search found the original parent ID with byte-identical Markdown.

Formatting, Clippy, and 30 default tests passed. The opt-in `audit_and_repair_disposable_index_while_preserving_durable_visibility` test passed with the cached ONNX model. It exercised missing and stale chunks, invalid vectors, deleted sources, stale forgotten rows, offline pruning, concurrent durable logging, archive and raw visibility, and a corrupt SQLite file. The Rust LSP returned clean results for some files and stale or timed-out responses for others. Cargo supplied the final verification.

## Reversible archive

The built binary logged a real implementation decision about reversible archive in an isolated Git worktree. After archiving one of two intentionally matching notes, ordinary `duplicates --exact --json` returned no pairs and `duplicates --exact --raw --json` returned one. Unarchive restored the ordinary pair. The original entry bytes matched throughout.

Formatting, Clippy, and 32 default tests passed. The opt-in `manual_archive_changes_search_visibility_without_reembedding` test passed with real ONNX inference. It confirmed immediate default and raw visibility changes, full rebuild persistence, unarchive, and no raw leakage after explicit forget. Additional tests verified multi-entry changes, dry-run, idempotency, nested consolidation and an interrupted ledger publication. Some LSP calls timed out, so Cargo supplied final verification.

## Standalone multi-process consistency

Formatting, Clippy, and 34 default tests passed. Twelve independent `nunc write` processes received unique durable receipts and saved all original bodies. A linked Git worktree had its own journal and distinct disposable index path.

The opt-in `standalone_read_after_write_and_concurrent_visibility_follow_the_contract` test passed with real ONNX inference in 26.98 s. It observed a stale result immediately after durable capture, then held the actual index lock until a search process was confirmed to hold a shared memory lock. It launched competing reindex, archive and forget processes before releasing the reader. That in-flight search returned the original snapshot. A successful reindex then made the new entry searchable, ordinary search excluded archived content, and raw search retained only the archived content among the two hidden IDs. Persistent-transport and cache coverage remain open in #37. The LSP timed out on the test file, so Cargo verified it.

## Registered source filtering

In an isolated Git worktree, the compiled binary logged a real decision about filtering candidates before scoring and registered two sibling documentation paths. From a nested working directory, `nunc search --json --limit 1 "what should constrain search candidates early" --source-file ./docs/decisions/source.md` returned exactly that file, with matched-chunk line provenance.

Formatting, Clippy, and 35 default tests passed. The opt-in `exact_source_filters_union_and_apply_before_ranking` test used real ONNX inference and covered ADRs, design files, RFCs, plans, incidents, research, recursive paths, multi-chunk documents, empty directories, and both directory and direct-file registration. A deleted file remained selectable until reindex removed its stale rows. Invalid paths were rejected without producing search output. The LSP timed out on the edited files, so Cargo supplied verification.

## Ranked shell output

The compiled CLI recorded and indexed a two-chunk development note about ranking parents for shell selection. `nunc search --type memory --ids --limit 1 "How can I send a unique memory selection into another command?" | xargs -r nunc archive --dry-run --json` passed exactly the UUID from the capture receipt to the archive preview. The first run placed the index inside Git and failed with the expected path error. Moving the index to a sibling directory fixed the fixture.

Formatting, Clippy, and 36 default tests passed. The opt-in `search_ids_orders_unique_parent_ids_and_preserves_visibility` test passed with the cached ONNX model in 34.91 s. It covered ranked IDs, chunk deduplication, Git entries, path filtering, empty output, archive visibility and forgotten entries. The LSP timed out on the edited files, so Cargo supplied verification.

## Model-free memory diff

In a temporary Git repository, the compiled CLI logged two revisions of a real duplicate-review decision. `nunc diff "$old_id" "$new_id" > review.patch` exited 1 with two UUID headers and the expected changed line. GNU `patch` applied the output to the first body, and `cmp` confirmed byte-for-byte agreement with the second body. The fixture never created an index or model cache.

Formatting, Clippy, and 39 default tests passed. Diff coverage includes identical entries, archived entries, empty and missing files, restored files with forgotten tombstones, Unicode, long lines, fenced code, CRLF, missing final LF, and large changed regions. Some Rust LSP responses were stale or timed out, so Cargo verified the final sources.

## Duplicate group review and cleanup preview

An isolated Git repository captured a real cleanup-policy note twice and a whitespace variant once. `nunc duplicates --exact` printed one group with the first capture as `KEEP`, the second as `DUPLICATE`, and the variant as `REVIEW`. Piping `nunc duplicates --exact --forget-ids` into `xargs -r nunc forget --dry-run --json` sent exactly the second UUID. All three files remained after the preview.

Formatting, Clippy, and 41 default tests passed. Tests exercised timestamp ordering, normalized-only matches, raw archive visibility, forgotten entries, consolidation lineage, and overlapping semantic groups with direct evidence. The opt-in `real_context_explanations_duplicates_and_lifecycle` test passed in 73.77 s with the cached ONNX model. It confirmed that the actual paraphrase appeared as a review-only semantic match with provenance on both sides and no suggested cleanup IDs. Several Rust LSP responses timed out, and Cargo supplied final verification.

## QMD comparison

The release binary logged the decision to compare byte-identical bodies and measure both finding a source and returning its evidence. The benchmark used isolated journal and QMD indexes and real ONNX and GGUF models. The first harness run exposed a QMD path-normalization bug when it emitted a relative Markdown path. Regression tests cover relative paths, absolute paths, and empty responses. The corrected matrix finished 306 query invocations. A separate run exercised the literal flag `--from-checkpoint` in four modes. Python LSP diagnostics were unavailable because pyright was missing. Four focused Python tests, Rust formatting, Clippy, and 41 default Rust tests passed. [Full methodology, results, and raw records](BENCHMARK_QMD.md)

## Budgeted attributed search

In the first measured run, admitting more parents at 2,000 estimated tokens crowded out some text from the top matches. Keeping the complete matched chunk where it fits and reserving space for local expansion restored all three benchmark evidence passages at 2,000 tokens. The 800-token trial still lost the backlog threshold, which a lower budget could reasonably omit. [Budget benchmark](BENCHMARK_QMD.md#follow-up-on-context-budgets)

In a separate Git fixture, the real executable logged the decisions about ranked allocation and returned offsets, then indexed both entries. The paraphrase “How do we stop a large result from crowding out other documents?” retrieved the allocation decision at rank 1 and the attribution decision at rank 2, using 460 of 1,000 estimated tokens. Formatting, Clippy, 46 default Rust tests, four benchmark tests, and the targeted ONNX integration test passed. Rust LSP diagnostics timed out on several edited files, and Cargo verified those sources.

## Markdown context bundle

The compiled CLI captured a development note containing a Unicode heading and a fenced Rust example. After indexing, `nunc search 'How do we preserve captured code blocks when exporting context?' --format markdown --context parent --max-tokens 600 > bundle.md` produced 1,557 bytes of attributed Markdown and included the original `render_source_excerpt();` line. Stderr reported 390 of 600 estimated tokens. No diagnostic appeared in the bundle.

Formatting, Clippy, 48 default Rust tests, and the targeted ONNX integration test passed. The integration parsed the bundle with CommonMark, verified that nested source headings and fences stayed literal, and checked normal, raw, forgotten, and one-token results. The first test incorrectly expected quiet stderr after a forget operation. The corrected fixture checks the freshness warning on stderr and confirms that reindex leaves the bundle's stdout unchanged. Rust LSP diagnostics timed out on some files, and Cargo verified those sources.

## Temporal search and activity timeline

In an isolated Git repository, the compiled CLI recorded decisions about local calendar bounds and explicit anchor deltas. `nunc search --since 1h --ids` returned both IDs in original event order. `nunc timeline --around "$anchor" --window 1h --json` returned only the other decision and recorded its signed delta as +24 ms. The repository used empty state and model paths, and neither directory was created. The CLI suite also exercised New York's 23-hour and 25-hour days and an imported Git commit dated in 2024.

Formatting, Clippy, and all 51 default Rust tests passed. The targeted real ONNX test passed in 20.19 s. It found two SQLite anchors with a date filter, reported one other activity from both overlapping windows, and preserved the ID-based timeline through a full rebuild. Cargo verified sources where Rust LSP diagnostics timed out.

## Dynamic topic discovery

An isolated repository grouped seven real development records from the context budget, Markdown bundle, and temporal-search work. It indexed them once and then ran `nunc topics --from 2026-11-21 --threshold N --json` with an empty model path. The default 0.90 threshold grouped the two budget allocation decisions at a minimum cosine of 0.923 and left five records ungrouped. At 0.85, the view mixed budgeting with some calendar and Markdown framing notes, and one calendar note was marked ambiguous. At 0.80, all seven landed in one group. These results support the conservative default and show why the groups need to be read as heuristics.

`nunc topics --around "$calendar_id" --window 18h --threshold 0.85 --json` returned six other records, omitted the anchor from membership, and kept the time-window scope separate. The deterministic fixture tests also cover overlapping semantic workstreams, an unavailable model with usable vectors, a newly captured record without vectors, and archive and forget visibility.

Formatting, Clippy, 53 default tests, and the real stored-vector integration test passed. The latter found separate SQLite and TLS groups without loading the model and completed in 7.78 s. Cargo verified files where Rust LSP diagnostics were stale or timed out.

## Search by example

An isolated Git fixture reused seven real development notes and indexed two excerpts from the CLI and architecture documentation. `nunc search --similar-to "$budget_id" --type memory --limit 3 --json` ranked the other budget allocation decision first at cosine 0.923. `nunc search --similar-to docs/context-budget.md --limit 4 --max-tokens 1500 --json` used two reference passages and returned the original budget decision first at cosine 0.928. Both runs excluded the reference and used an empty model-cache path.

Formatting, Clippy, and 55 default tests passed. The real search-by-example and topic regression tests passed. They checked distinct parent ranking, Markdown, IDs, source filtering, stored-vector operation, and the archived, forgotten, changed and unindexed reference cases. Cargo verified files where Rust LSP diagnostics timed out.

## Retrieval diagnostics

In the search-by-example fixture, searching with `--source-file docs/context-budget.md --limit 1 --max-tokens 1 --explain --json` counted four chunks in the source type scope and two after the path filter. It scored both and deduplicated them to one parent. That parent survived top-K and was omitted by the one-token budget. The trace matched the empty result and the index reported current.

Formatting, Clippy, all 55 default tests, and the targeted ONNX CLI test passed. The CLI test restored a stale index in an isolated fixture to confirm that the pipeline counts a forgotten row without exposing its ID or text. It also checked temporal filtering, reference exclusion, archive visibility, empty scope, top-K, and Markdown diagnostics on stderr. Cargo verified files where LSP diagnostics timed out.

## Offline keyword retrieval

An isolated Git repository captured the decision to use FTS5 triggers over shared SQLite chunk rows. With the model path absent, `nunc reindex --keyword-only --source docs` indexed two chunks and embedded zero. `nunc search --mode keyword --explain --json -- --keyword-only` returned the development decision at rank one, line 1, with a literal match and native BM25 around −0.000000819. Searching for `docs/index.md` returned that exact registered path even though the path was absent from its body. The cache directory remained absent.

Formatting, Clippy, and all 57 default tests passed. The targeted real ONNX test passed in 22.11 seconds and verified that a later normal reindex produced a shared chunk ID for keyword and semantic results. The first full test run exposed a race in the FIFO fixture, which enumerated temporary files during atomic writes. Restricting its reader to published Markdown fixed the rerun. LSP timed out for the last index and fixture edits, which Cargo verified.

## Hybrid retrieval and branch explanations

The real executable logged the RRF normalization and recency decision in the same isolated fixture. After a model-free refresh, `nunc search --mode keyword --json 'reciprocal rank fusion'` returned the decision first. A regular reindex with the prepared E5 cache embedded all four chunks. Then `nunc search --mode hybrid --explain --json 'How do we blend ranked text and vector results?'` returned the decision first at line 1. The explanation reported cosine 0.8192 and BM25 −0.6657, rank one in each branch, two RRF contributions of 0.5, and final score 1. The pipeline reported four distinct fused chunks.

The first Sparrow pass found that `design/patch-review.md` returned no keyword results even though the fixture indexed `docs/design/patch-review.md`. Indexed source path suffixes now match on whole components when a full path is absent. Repeating the exact query in that fixture returned the expected path at rank one with no warnings and a metadata-only exact match.

Formatting, Clippy, all 58 default Rust tests, and four benchmark harness tests passed. Two opt-in E5 tests passed. The hybrid integration checked repeatable rankings, missing branch evidence, archive and forget, full reindex, and filter and budget counts. The semantic diagnostics regression checked stale forgotten rows, temporal filters, exact-file scope, and Markdown stderr. LSP returned stale or incomplete feedback for several files, so Cargo verified the final source.

## Search scale profiling

In the isolated development journal, the executable logged the decision to time the durable snapshot check separately. `nunc reindex --keyword-only` indexed five chunks with zero embeddings. `nunc search --mode keyword --limit 1 --json 'freshness profiling'` retrieved that decision at rank one.

On the generated 1,000-chunk fixture, a profiled model-free keyword query returned ordinary search JSON on stdout and a tagged timing record on stderr. The trace measured about 4.6 ms in the keyword scan and 33 ms in the snapshot freshness check. The fixture and timing process run independently of the development journal.

Formatting, Clippy with both feature settings, all 59 default Rust tests, the targeted profiling executable test with the feature enabled, and six Python benchmark tests passed. The profiling test compares stdout byte for byte with opt-in disabled and confirms that the default build leaves stderr quiet. Cargo checked files where Rust LSP timed out. The Python language server was unavailable, and the Python tests exercised the changed scripts.

## Persistent search

The development journal captured the decision to share the watcher’s ONNX session and reopen the read connection after atomic index replacement. An isolated offline reindex processed seven chunks with zero embeddings. Keyword search for “persistent ONNX SQLite readers” recovered the decision first.

The local benchmark used a profiling-enabled release build and compared the same real semantic query across five standalone invocations, one cold socket request, and five warm socket requests. All returned byte-identical JSON. Warm requests had a median of 50 ms and each trace embedded the query without loading the model again. [Resident benchmark](BENCHMARK_SCALE.md#resident-semantic-search-at-1000-chunks)

Formatting, Clippy in both feature configurations, all 63 default Rust tests, the opt-in real-ONNX socket parity test, and six Python benchmark tests passed. Socket integration covered concurrent clients and FIFO writes, index replacement, archive and forget, framing errors, queue bounds, and stale socket recovery. The sandbox restricted socket binding. The executable tests and benchmark ran with local socket access outside that sandbox. Cargo checked the Rust files where LSP diagnostics were stale. The Python language server was unavailable.

## Resident query-vector cache

The profiling-enabled real executable compared a distinct primer, one warm miss, and five exact hits using the pinned model and 1,000-chunk scale fixture. Each measured query returned byte-identical standalone JSON. Cache diagnostics showed two misses followed by five hits. The embedding timer ran only on misses. The opt-in socket test verified that repeated, previously warmed queries immediately respect archive and forget, including after a full rebuild.

Formatting, Clippy in both feature configurations, 66 default Rust tests, the targeted real ONNX socket test and six Python benchmark tests passed. The Rust LSP diagnostics timed out, and the Python language server was unavailable. Cargo and the executable runs verified the changes.

## Source freshness shortcut

The 100,000-chunk comparator confirmed byte-identical exact-file results in semantic, keyword, and hybrid modes. Freshness validation fell from 2.8–3.0 seconds to roughly 0.88 seconds per request. An isolated development journal saved this finding and recovered it first with keyword search for “source metadata byte identical”. [Benchmark](BENCHMARK_SCALE.md#source-freshness-shortcut-at-100000-chunks)

Formatting, Clippy in both build configurations, all 67 default Rust tests, two real ONNX tests for source filtering and search by example, and six Python benchmark tests passed. The freshness regression detects edits with restored mtime, preserves warnings after a metadata-only touch, and checks legacy fallback. Rust diagnostics timed out and the Python language server was unavailable. Cargo and the Python harness verified the touched paths.

### Changed sources at scale

On the 100,000-chunk fixture, the manifest comparator changed and restored the requested source's mtime. The exact-file query stayed current and matched the older binary byte for byte in all three modes. The freshness stage took 1.31–1.43 seconds after the touch, compared with 3.08–3.18 seconds before. The unit test checks that only changed and unreliable sources are reopened. Formatting, both Clippy configurations, 68 default Rust tests, the real-model search-by-example test, and six Python tests passed. Cargo replaced timed-out Rust diagnostics. The Python language server was unavailable. [Measurements](BENCHMARK_SCALE.md#changed-source-metadata)

### Directory and mixed scope

The local journal captured the binary path-range decision and recovered it first with keyword search for “binary SQLite path interval”. The 100,000-chunk directory comparison and exact-file control returned byte-identical before and after JSON in all three modes. A CLI test verifies a mixed directory, file and memory union, including a nested file selected twice and an excluded sibling directory with a shared prefix. Formatting, both Clippy configurations, 69 default Rust tests, the targeted E5 source-filter test, and six Python tests passed. Rust LSP diagnostics timed out, and the Python language server was unavailable. [Measurements](BENCHMARK_SCALE.md#indexed-directory-and-mixed-scopes)

### Journal freshness

A profiling-enabled release build compared 2,000 Markdown entries and 10,000 chunks. All three modes produced byte-identical JSON. Median freshness fell from 134–146 ms to 17–24 ms. The development journal recorded that result and recovered it at rank one with the query “journal input manifest summary”. A unit test counts reopened entries and checks eligibility when a previously unpublished summary appears in the ledger. CLI coverage includes metadata-only touches, same-size body edits with mtime restored, malformed entries, archive and forget. The real ONNX socket test verified all three modes with a mixed source and journal scope before and after forget. Formatting, both Clippy configurations, 71 default Rust tests, the targeted ONNX test, and six Python tests passed. Cargo verified files with timed-out Rust diagnostics. The Python language server was unavailable. [Journal comparison](BENCHMARK_SCALE.md#journal-body-validation)

## Paired scale measurements

The isolated development journal captured the decision to require transport output parity and distinguish warm misses from exact hits. `nunc reindex --keyword-only` indexed 15 chunks with zero embeddings. `nunc search --mode keyword --limit 1 --json PairedBench` recovered the decision at rank one with its Markdown path.

`python3 -B -m benchmarks.performance.run --reuse-fixtures --transport paired --topics 1 --rounds 2` ran the real profiling build against the prepared E5 cache and four isolated indexes. All 216 warm CLI responses matched standalone JSON byte for byte. Per-query traces confirmed 48 warm misses and 96 exact hits across the vector modes. Twelve separate primers measured cold-server wall time, and four separate index refreshes each reused all embeddings. The summarizer accepted all 317 raw rows, and rendering the archived gzip reproduced the same report. Four performance and four retrieval Python tests passed. The Python language server was unavailable. [Results and full invocation](BENCHMARK_SCALE.md#paired-standalone-and-resident-scale-matrix)

## Short-memory review

The isolated development journal captured why short-memory review uses the shared offline token estimate. After `nunc reindex --keyword-only`, `nunc search --mode keyword --limit 1 --json ShortReview` recovered the decision at rank one. With the model cache set to a nonexistent path, `nunc short --max-tokens 60 --json` returned the decision with 52 estimated tokens and its repository-relative Markdown path. `nunc short --max-tokens 60 --ids` included its UUID, and the cache path remained absent.

The CLI test covered an inclusive cutoff, a small section within a long entry, Markdown punctuation, Unicode, archived and forgotten entries, registered source exclusion, deterministic ties, and incompatible output flags. Formatting and Clippy with and without profiling passed. The default Rust suite passed 73 tests and skipped 16 opt-in model tests. The separately selected real-ONNX socket test initially reported the missing `NUNC_TEST_MODEL_CACHE` setting and passed after it was pointed at the prepared E5 cache. Cargo verified the touched files where Rust LSP diagnostics timed out or were stale.

## Unchanged watcher cycles

The isolated development journal recorded why the watcher compares input stamps before taking write locks. `nunc reindex --keyword-only` indexed 16 chunks with zero embeddings. `nunc search --mode keyword --limit 1 --ids WatchStamp` recovered the recorded entry first.

The profiling comparator tested both release builds on the same 100,000-chunk fixture. Each build's standalone and resident JSON matched. Across five warm requests per build, the maximum index-read stage was 21.752 seconds before and 0.731 ms after the change. [Samples and method](BENCHMARK_SCALE.md#unchanged-watcher-lock-contention)

Formatting, Clippy with and without profiling, 74 default Rust tests, and the opt-in E5 watcher test passed. The watcher tests cover source replacement and deletion, new entries, recovery of a restored tombstoned file, and restart. Cargo verified the files after Rust LSP diagnostics timed out.

## Foreground source watcher

In the isolated development journal, `nunc log` recorded why scoped refresh preserves out-of-scope revisions. `nunc reindex --keyword-only` indexed 18 chunks with zero embeddings, and `nunc search --mode keyword --limit 1 --ids WatchScope` returned the decision first.

The real CLI test started `nunc watch --source docs/focus/` with redirected stdin in an isolated Git worktree. Keyword searches caught up after an offline rename, an atomic save, a five-file burst, and a branch switch. The sibling directory retained its earlier index rows throughout the scoped run. Forgetting an indexed memory while the scoped watcher ran preserved subsequent source updates. A default-scope run reconciled a new memory while archive, forget, and manual reindex ran through the normal CLI. Both watcher processes exited cleanly and left stdout empty.

The scoped index test verified a new index bootstrap, zero new embeddings on an unchanged rename, and agreement between the complete content manifest and the projected index after an explicit forget. A default CLI test also verified diagnostics and clean shutdown with an absent model. Formatting, both Clippy configurations, 76 default Rust tests, and two opt-in E5 watcher tests passed. Cargo verified the files where Rust LSP timed out. [Watcher commands](CLI.md#watch-registered-sources)

## Entry metadata and filtered ranking

`nunc write --meta author=codex --meta topic=metadata` saved a development decision about keeping metadata and embeddings independent in the isolated journal. `nunc reindex --keyword-only` reported 19 chunks and zero new embeddings. `nunc search --mode keyword --json --filter author=codex --filter topic=metadata MetadataRoadmap` returned that entry first, with both fields and its relative Markdown path. The same query with `author=Codex` returned an empty result list.

The unit tests checked legacy JSON front matter, YAML strings with Unicode, embedded equals signs, quoting, trailing spaces and multiline values, and rejection of malformed or reserved fields. A metadata-only refresh reused the existing vector and updated the projection. [CLI commands](CLI.md#filter-by-entry-metadata)

The model-free CLI test found an entry beyond the unfiltered top result and checked source constraints, IDs, JSON, Markdown, archive and forget. An invalid YAML value stopped reconciliation and preserved the previous index. Restoring the header and rebuilding recovered the same filtered hit. The opt-in E5 test checked both vector modes and search by example, then verified that the foreground watcher noticed a metadata-only edit. Formatting, both Clippy configurations and all 80 default Rust tests passed. Cargo verified files where Rust LSP diagnostics timed out.

## FIFO metadata

In a new temporary Git repository, the development process started `nunc serve --boundary demo` with the prepared E5 cache. A single FIFO write sent `author=codex`, `topic=framing`, the line `nunc-metadata:demo`, a real note about frame validation, and `--demo`. The published Markdown retained all 142 body bytes. The server watcher indexed the note, and `nunc search --filter topic=framing --json "What prevents a partial message from being recorded?"` returned the saved entry first with both fields and no warnings.

Parser tests verified split reads, legacy Markdown, LF and CRLF, empty metadata, rejected duplicates and reserved keys, and recovery at the next frame. The executable test compared metadata from raw FIFO and direct capture through a model-free filtered search. A split metadata writer shared the existing writer lock with six large CLI clients. Formatting, Clippy with and without profiling, and all 83 default Rust tests passed. Cargo verified the files after Rust LSP diagnostics timed out. [Protocol examples](REPO_FIFO.md#optional-metadata)

## Separate-root design baseline

A two-repository trial ran the current executable from the application checkout with `NUNC_REPO_ROOT` set to the memory checkout. Two tagged writings and a Git ingest created three entries in the memory checkout. The application checkout remained free of `.nunc`. After `nunc reindex --keyword-only`, a keyword query returned both tagged notes and returned one with `--filter project=app`. `nunc git ingest HEAD` captured the memory checkout's SHA, which differed from the application's SHA.

The isolated development journal captured the design decision to keep the store's existing index identity and require an explicit working project ID. `nunc reindex --keyword-only` indexed 20 chunks with zero new embeddings. `nunc search --mode keyword --limit 1 --ids TwoRootDecision` returned the design note first. [Design proposal](ADR_SEPARATE_MEMORY_ROOT.md)

## Reindex terminal progress

An isolated checkout ran `nunc reindex --full` with the prepared E5 cache and stderr attached to a pseudo-terminal. The display redrew 197 times in 29.5 seconds and showed the embedding phase. The terminal summary reported 38 newly embedded chunks and zero reused, unchanged, skipped, deleted, or failed chunks. Stdout remained `Indexed 38 chunks (38 embedded, 0 deleted)`.

A second trial held the memory lock during `nunc reindex --full --keyword-only`. After two visible redraws, the test sent SIGINT and released the lock. The CLI cleared the indicator, reported interruption and left the previous keyword result searchable. The pending note had not entered the published index.

In the isolated development journal, `nunc log` captured the stderr and cancellation design. `nunc reindex --keyword-only --no-progress` indexed 21 chunks, and keyword search for `ProgressDecision` recovered the note first.

Formatting, both Clippy configurations and 86 default Rust tests passed. CLI tests covered terminal completion and a model-loading failure, empty and unchanged indexes, redirected stderr, `CI`, and `--no-progress`. The existing transactional tests exercised partial indexing failure and rollback. Cargo verified the source files where Rust LSP timed out. [CLI reference](CLI.md#reindex-progress)

## Interactive duplicate review

An isolated Git checkout ran `nunc duplicates --interactive --exact --raw` in a pseudo-terminal against two disposable notes and a dependent consolidation. The preview displayed the direct dependency warning. Ctrl-C at confirmation preserved the candidate. An external edit after the preview rejected an otherwise correct confirmation and preserved the entry. With the reviewed content restored, entering the exact UUID phrase removed only the selected note and left the other note and consolidation intact. Stdout remained empty.

A second isolated checkout indexed two differently worded WAL notes with the local E5 model. `nunc duplicates --interactive --threshold 0.5` displayed both full bodies with semantic similarity. Quitting preserved both. The development journal recorded the revision and dependency checks, and keyword search for `DupReviewDecision` recovered that decision first.

The default Rust suite passed all 92 enabled tests. Added tests covered non-terminal rejection, conflicting script flags, skip and keep actions, EOF and incomplete confirmation, full-body paging, escaped terminal controls, refreshed group state, and no-cascade dependency handling. Formatting and both Clippy configurations passed. Cargo verified files where Rust LSP diagnostics timed out. [Interactive review commands](CLI.md#duplicate-discovery)

## Opt-in retrieval feedback

In a temporary Git checkout, two development notes captured the separate feedback transaction and terminal-only progress decisions. Real E5 indexing produced two embeddings. The same paraphrased question about feedback locking ran in semantic, keyword and hybrid modes with one explicit case and category. Two results per run received explicit judgments. The offline report showed full judgment coverage, judged precision 0.5 and observed reciprocal rank 1.0 for each mode. This is a single paired smoke case. The export omitted query and note text, paths and filenames. Clear left an empty export.

Formatting, both Clippy configurations, 93 default Rust tests and all seven retrieval Python tests passed. The CLI test verified byte-identical search stdout with and without recording, repeated labels, unknown IDs, changed and forgotten entries, and clearing a corrupt store. Cargo and Python tests verified the files where LSP diagnostics were unavailable or timed out. [Feedback commands](CLI.md#opt-in-retrieval-feedback)

## Evidence benchmark design

In the isolated development journal, `nunc log` recorded why the follow-up to Sparrow pairs document ranking with verified evidence delivery at equal output budgets. `nunc reindex --keyword-only --no-progress` indexed 25 chunks. `nunc search --mode keyword --limit 1 --ids EvidenceBenchmarkDecision` returned the exact UUID printed by capture. The seven existing retrieval tests passed and the example byte ranges in the design matched their canonical text. Controlled benchmark runs require the pilot corpus and scorer. [Benchmark design](BENCHMARK_EVIDENCE_PLAN.md)

## Watcher isolation

`nunc log` recorded why the benchmark needs separate lock wait and hold timings. With the prepared E5 model, `nunc reindex --no-progress` indexed 26 chunks. The paraphrased semantic query “How do we distinguish lock ownership time from query delays caused by a background poller?” returned the saved note at rank 1 with score 0.858 and line provenance.

The earlier scratch fixture used an older query schema. Regenerating it with the current fixture generator produced 1,000 indexed chunks and 256 embeddings. At four sizes and in the entry-only control, 909 resident responses matched within each query case across watcher and freshness conditions. A temporary E5 cache disappeared between benchmark runs. The 100,000-chunk run succeeded when retried against the prepared user cache. The sandbox denied Unix socket binding, so the benchmark and socket tests ran with Unix socket support enabled. In a separate fixture, all four queued readers observed the complete source batch after publication.

The full default Rust suite passed 94 tests with 18 model-dependent tests skipped by default. Both opt-in profiling tests, both Clippy configurations, formatting, and all five Python performance tests passed. Rust LSP timed out on five source files and the CLI test file, and Cargo checked them. [Measurements](BENCHMARK_WATCHER.md)

The follow-up logged why the exact-file tail result changes the publication design. The real model embedded one new chunk. Two broad semantic paraphrases retrieved related earlier benchmark notes and missed the new note in the first three hits. `nunc search --from 2026-12-01 --limit 3 --json` with the narrower question about exact-file lookup and source validation returned the saved note at rank 1 with score 0.816. The date came from `--from`. A trial with `--since` rejected the date because that flag accepts a duration.

The exact-file tail trial verified 100 repeats per condition. The staged overlap trial confirmed that all four readers spanned preparation, chunking, passage inference and SQLite commit, then returned the newly published snapshot. Single, burst, and continuous edits eventually returned the final generation. When the watcher started without its model, old hits remained available with a stale warning. Restarting with the prepared model published the pending batch. Default and profiling builds each passed 94 enabled Rust tests, and all six Python performance tests passed. [Extended measurements](BENCHMARK_WATCHER.md)

The separate model-backed suite passed 17 of 18 tests on its first run. The Markdown bundle test expected a stale warning after forget even though the purge had already removed the entry from the input manifest. The revised test requires quiet stderr immediately after forget and byte-identical Markdown after rebuilding. Its targeted model-backed rerun passed. Formatting, both Clippy configurations, and all seven Python retrieval tests passed.

## Scoped source publication

In the isolated development journal, a date-scoped semantic search located the earlier freshness benchmark decision before `nunc log` saved the staged publication design. In a separate temporary Git repository, `nunc sync --source-file docs/sync.md --json` built a partial index with one new embedding. A paraphrased semantic query about keeping readers available during encoding returned that source at lines 1–3 with score 0.8182.

The real-model CLI test published an exact file, reconciled a removed directory, and published a staged rename using current worktree text while preserving an existing memory. The race test acquired both exclusive locks during synthetic embedding and injected a source edit and a concurrent index publication in separate runs. Each attempt retried and preserved the latest revisions. In three pairs of real-model watcher runs, median ledger hold fell from 6,044.35 ms to 7.63 ms. All keyword responses matched within each pair. A preliminary run accidentally used identical executables from a shared Cargo target directory. The comparator now rejects that case, and the published report uses distinct binaries. [Scope and measurements](SOURCE_SYNC.md#scoped-watcher-comparison)

Formatting and both Clippy configurations passed. Default and profiling builds each passed 96 Rust tests. Both targeted model-backed CLI tests and all six Python performance tests passed. Some LSP diagnostics timed out and Cargo checked those files.

## Read after journal capture

In an isolated Git repository, `nunc reindex` initialized a semantic index. A subsequent `nunc log` saved and published a note. A paraphrased semantic query immediately retrieved the same ID with score 0.8161 and empty warnings. With the cache redirected to an absent path, a second capture still printed `Saved` and reported indexing pending. Restoring the model and running `nunc reindex` made that note searchable.

The isolated development journal exercised another recovery case. Its old manifest configuration was incompatible, so the first capture reported pending indexing and retained its file. After reindex, keyword retrieval returned that note's ID. The next `log` and keyword search returned the same new ID without a reindex between them. The offline integration test also verified direct log, metadata-bearing write, and FIFO publication while an external source remained pending. [Journal publication design](SOURCE_SYNC.md#journal-publication)

## Journal-only recovery

In an isolated Git repository with a semantic index, an edit to a saved note and a separate edit to a registered source were left pending. `nunc sync --journal --json` reported one new embedding and one deleted obsolete chunk. A paraphrased query recovered the edited note at its original ID with score 0.8648. The previous source remained visible, the external edit remained unpublished, and search reported stale inputs.

The isolated development journal returned the new recovery decision immediately after `log`. A separate warning identified stale inputs. `sync --journal --json` removed 11 obsolete index chunks without embedding anything, and the same query then returned the decision without a warning.

Offline CLI tests verified fresh journal-only initialization, repeatable no-change recovery, watcher-driven deletion, and cleanup of a restored tombstoned file. A separate test verified that Git capture and consolidation both published their journal records while a source edit stayed pending. Formatting, both Clippy configurations, 99 enabled tests in each Rust suite, and 13 Python checks passed. [Recovery commands](CLI.md#recover-journal-changes)

## Adaptive default watcher

An isolated repository initialized an offline journal with `nunc sync --journal --json`, then saved the scheduler decision with `nunc log`. A keyword search returned the saved UUID immediately. In the profiling integration test, the default watcher for an empty source registry emitted journal profiles only. Another test recovered an edited note while model-backed source publication remained pending.

During 48 sustained replacements of one file in the varied 419-chunk fixture, four concurrent keyword clients observed the final revision. Adaptive submission published and embedded once. Immediate submission published and embedded four times. The recorded final visibility lag was 0.71 seconds and 0.73 seconds respectively. All four scale fixtures reached their final source generation. The 100,000-chunk run measured 5.28 seconds of final visibility lag and 87.30 ms of ledger hold in the publication cycle. Its 16 query samples provide coarse tail estimates. [Scheduler trials](SOURCE_SYNC.md#adaptive-watcher-trials)

Formatting and both Clippy configurations passed. The default and profiling suites passed 102 and 103 tests respectively. Two real-model watcher tests passed, including branch switches, restarts, and a source update while a corrupted journal entry prevented recovery. All 13 Python checks passed.

## Published-snapshot search

An isolated Git repository captured the decision through `nunc log` and embedded it once through `nunc reindex --no-progress`. The paraphrased query `nunc search --freshness off --explain --json 'Why can socket retrieval skip visiting every file on disk?'` returned the saved entry as the first hit with cosine similarity 0.8334 and reported `unchecked`.

The socket integration test edited a registered file while a keyword index and empty model cache kept the previous revision published. Default resident search returned the old hit with no warning. Both standalone and explicit socket `--freshness full` returned the same hit and a stale warning. Editing repository config changed the resident default without a restart, and explicit `--freshness off` overrode it. On the unchanged 100,000-chunk fixture, all 44 benchmark responses matched and the warm exact-file keyword median dropped from 767.7 ms to 24.9 ms with the watcher off. [Published-snapshot comparison](BENCHMARK_WATCHER.md#published-snapshot-policy)

Formatting and both Clippy configurations passed. The default and profiling Rust suites passed 103 and 104 tests respectively. The opt-in socket test passed with the real multilingual model, including archive and forget visibility. All 13 Python checks passed.

## Explicit publication

The 0.3.2 executable saved the watcherless publication decision with `nunc log` in the isolated development journal. The search `nunc search --freshness off --explain --json 'Can the Unix endpoint keep accepting writes while we control when file edits appear in the index?'` retrieved that UUID first with cosine similarity 0.8438 and reported the projection revision.

The real-model socket test held source modifications, one addition, and one deletion pending with `serve --search-socket --no-watcher`. `sync --source-dir docs/selected` published the complete selected revision while retaining an earlier revision outside the scope. The FIFO published a newly captured note, and the same projection survived a server restart. Formatting, both Clippy configurations, the default (103 tests) and profiling (104 tests) suites, and 13 Python checks passed. The real-model test ran separately.

The optimized watcherless CLI returned byte-identical search responses on unchanged indexes of 1,000 to 100,000 chunks. Four clients per run saw complete post-publication results in keyword, semantic, hybrid, and exact-file hybrid modes. [Benchmark details](BENCHMARK_WATCHER.md#opt-in-explicit-publication)

## Hit freshness

An isolated source edit left the published text searchable. `nunc search --freshness hits --mode keyword --json FreshnessMarker` returned the published revision and `possibly_stale` for its source path. An early integration test uncovered a chunk ID being used to retrieve parent metadata. After correcting that lookup, a development note recorded the decision, and the query `Why should source metadata lookup use the document identity rather than the passage identifier?` returned that note first with cosine similarity 0.8917.

Tests cover source changes with an unchanged modification time, same-content touches, missing paths, inaccessible directories, symlink replacements, duplicate hit paths, a journal-only query and legacy index hydration. Real socket benchmarks paired 88 policy requests on two source filesystems. All pairs produced the same ranking and hit content. [Benchmark details](BENCHMARK_WATCHER.md#hit-only-metadata-checks)

## Git-triggered source publication

The Git integration tests installed source hooks in temporary repositories. Root-commit publication selected only the committed source. With the cache absent, Git succeeded and the failed sync kept the request queued. After restoring the model, `nunc sync --queued-git` published it. Further real Git operations verified a rename, deletion by amend, branch checkout, merge, and repeated empty sync. A concurrent enqueue test kept newer requests after an older generation completed. Hook management preserved both a third-party hook and the existing nunc capture hook.

The profiling benchmark installed a real post-commit hook, edited a registered file in six separate commits, and observed all six revisions in socket searches. Git command time had a 14.0 ms median with the hook, while publication became visible a median 1.99 seconds after the commit. The profile attributed all six publications to the Git queue. [Benchmark details](BENCHMARK_WATCHER.md#git-triggered-publication)

In the isolated development journal, `nunc log` saved the queue-generation decision. The paraphrased query `How can another commit arrive during indexing without losing its scheduled refresh?` retrieved it first with cosine similarity 0.8784.

## Watcher threshold and scale trials

The threshold comparison completed nine watcher trials and one explicit control on the 1,000-chunk fixture. The separate scale matrix completed 12 trials and 4,036 queries across 1,000 to 100,000 chunks. The socket bind was denied in the benchmark environment, so four standalone clients queried the same published projection while the foreground watcher ran. Every trial returned the final revision. The raw traces record overlapping reads, lock timings, and actual embedding counts. [Publication workload matrix](SOURCE_SYNC.md#publication-workload-matrix)

In the isolated development journal, `nunc log` saved the decision to keep the scheduler defaults. A query about debounce and batching ranked that note second at cosine similarity 0.8465. The more specific paraphrase `Which watcher timing avoided computing duplicate vectors when one source was being edited repeatedly?` ranked the same note first at 0.8232.

## Component measurement

The optimized runner exercised 14 components. The same-binary control produced apparent wall-time changes in its first pass, which prompted recording thread CPU time as a second clock. The final control retained both clocks and classified every case as inconclusive. The [baseline](BENCHMARK_COMPONENTS.md#measured-baseline) reports which workloads need a quieter environment for small comparisons.

In the isolated journal, `nunc log` saved the decision to measure both clocks. `nunc search --freshness off --explain --json 'How can we tell whether an apparent Rust performance gain is caused by measurement jitter?'` returned that note second with cosine similarity 0.8367. Two visible issue-tracking instructions were also captured verbatim in that local journal.

## Structural assessment

`nunc write --meta topic=refactoring` saved the decision to isolate candidate selection before adding co-usage retrieval. `nunc search --freshness off --explain --json --filter topic=refactoring 'Which search responsibilities should be isolated before introducing correlation-based retrieval?'` returned that note first with cosine similarity 0.8222.

The assessment added three characterization tests. They compare scoped SQLite publication with rebuilding the same durable inputs, exercise tied ranking in both scan orders, and verify that a socket query records one sanitized feedback run while preserving stdout. [Refactoring assessment](REFACTORING_PLAN.md)

## Ranked candidate collection

Before moving the scan, `nunc search --freshness off --explain --json --filter topic=refactoring 'Where should ranking end before adding retrieval by co-occurrence?'` retrieved the earlier structural decision first at cosine similarity 0.8540.

The refactored binary saved the scan cancellation and index lease decision with `nunc write --meta topic=ranking-boundary` in the same isolated journal. After `nunc reindex`, the prompt `Where does an interrupted index scan emit its error and when is its lock released?` returned the newly saved note first at 0.8331. The explanation recorded one candidate scored and one returned, with line provenance and the pinned model revision.
