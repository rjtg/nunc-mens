# Refactoring assessment

The review starts from `f9ba3e1` (0.3.5) and the [component benchmarks](BENCHMARK_COMPONENTS.md). The three proposed changes separate responsibilities that already affect feature work. Each has its own verification boundary and an explicit place in the implementation order.

## Existing boundaries and coverage

| Area reviewed | Current boundary and coverage | Assessment |
| --- | --- | --- |
| Capture, repository, and filesystem | `repo` resolves discovery and safe paths. `fs` provides bounded reads, lock files and atomic publication. `entries` owns Markdown parsing and persistence. FIFO framing stays in `protocol`, with sessions and I/O in `fifo`. Unit tests cover framing, malformed input, metadata and exact body preservation. CLI tests cover fallback, concurrent writers, symlinks, and restart. | Keep these boundaries. Follow [#43](https://github.com/rjtg/nunc-mens/issues/43) for any separate-root change. |
| Durable visibility and history | `ledger` owns tombstones and archive state. `forget` applies cleanup under the ledger guard. `git` captures history and `git_source_sync` queues scoped publication. Tests cover interrupted durable operations, non-cascading forget, concurrent consolidation, hook coexistence and queue generations. | Keep the ledger authoritative. Git capture and source-sync hooks have distinct outputs and share safe hook path and ownership helpers. |
| Snapshot and projection | `documents` handles manifest observation and safe source opens. `index`, `index_source`, `index_source_observations`, and `index_health` write, inspect, and repair the rebuildable projection. Tests cover rollback, version compatibility, retained readers, corruption, source drift, rename/deletion and partial publication. | Share the transaction steps that must agree while preserving streaming and staged preparation. |
| Embeddings and chunking | `model` validates cached artifacts and owns ONNX lifetime, artifact invalidation and the bounded query cache. `vectors` owns conversion and scoring. `chunk` owns CommonMark layout and provenance. Tests cover malformed vectors, cached model identity, Unicode, headings, lists, and fences. | Keep the existing seams. Vector scoring improvements belong to [#33](https://github.com/rjtg/nunc-mens/issues/33) when measurement warrants them. |
| Retrieval and delivery | `search` coordinates candidate retrieval, ranking, and index-backed context. Focused submodules own examples, fusion, diagnostics, budget, freshness, and Markdown. The socket reuses CLI parsing and rendering with cancellable reads and a bounded queue. Existing tests exercise model availability, provenance, recall filters, context budgets, archive/forget and socket recovery. | Separate rank execution from context delivery, then make the shared CLI request boundary explicit. |
| Activity and review | `timeline`, `topics`, and `short` expose durable activity views with focused vector reuse. `duplicates` separates scoring, groups and the interactive review. `diff` owns body comparison. `feedback` stores opt-in judgments outside SQLite. Tests cover time boundaries, duplicate decisions and feedback privacy. | Extend diff preview in [#54](https://github.com/rjtg/nunc-mens/issues/54). Preserve the different thresholds and ranking goals of search, topics and duplicate review. |
| Diagnostics and performance | `profile` isolates instrumentation, `reindex_progress` controls progress, and the Linux test-only microbenchmark calls real components. CI runs formatting, Clippy, and default Rust tests. The profiling suite, model-backed tests, regression fixtures and performance runners complement CI. | Continue reporting correctness and timing separately. Compare timings on the same host and inspect noisy cases individually. |

## 1. Separate ranked candidate retrieval from result assembly

[Implementation issue #55](https://github.com/rjtg/nunc-mens/issues/55)

Before #55, [`search_with`](https://github.com/rjtg/nunc-mens/blob/f9ba3e1/src/search.rs#L483) owned query resolution, lock acquisition, both SQL scans, ranking, fusion, chunk materialization, budgeting, freshness and time neighbors. [Candidate collection](../src/search/candidates.rs) now owns the scans, visibility and temporal predicates, ranking, and fusion. It uses the existing shortlist insertion and fusion functions. Its output gives [#50](https://github.com/rjtg/nunc-mens/issues/50) a place to extend retrieval independently of result rendering and freshness.

1. Keep input resolution and ledger/index lease ownership in the orchestrator. Extract candidate collection and shortlist diagnostics using a borrowed reader, resolved scope, and cancellation checkpoint.
2. Keep materialization and budget processing inside the index read lease. Pass only the ranked shortlist and measurements forward. Keep disk freshness and chronological neighbors at their existing points in the pipeline.
3. Keep the existing SQL predicates, exact explain counters, branch limits, score math and tie breaking. Leave new ranking algorithms to their respective feature issues.

**Verification.** Shortlist tests cover ties and repeated parents in both scan orders. The cancellation test interrupts a SQLite keyword scan after the first 256 rows and checks that the original error propagates. On a shared 1,000-chunk index with the pinned model, the baseline and refactored binaries produced byte-identical output in 16 standalone and socket cases. The matrix covered all three modes, explanations, exact-file and directory scope, `--raw`, budgeted section context, attributed Markdown, and search by example.

The component and resident comparisons exercised the same production stages. Timing was inconclusive across the repeated runs. [Measured results](BENCHMARK_COMPONENTS.md#ranked-candidate-extraction)

## 2. Establish a shared SQLite projection write boundary

[Implementation issue #56](https://github.com/rjtg/nunc-mens/issues/56)

[`update_rows`](../src/index.rs#L699) performs rebuild and full-scope incremental work with streaming batches and cached layouts. [`Prepared::new` and `Prepared::apply`](../src/index_source.rs#L226) prepare scoped source or journal updates before publication locks. The paths already share row primitives. They still assemble parent metadata, configure the transaction, and maintain seen-row sets separately. Future schema work must update both paths in lockstep.

1. Characterize the common projection with deterministic embeddings. Share only the seen-row setup and stable parent metadata writes where both paths agree.
2. Give the common transaction finalization steps one owner. Keep deletion scopes, preparation lifetimes, progress reporting and counters explicit at each caller.
3. Preserve scoped inode/data-version and source-stamp revalidation. Keep streaming full refresh, its existing cached-layout reuse, and staged source publication. Consolidate additional decisions only where parity tests show the contract matches.

**Risk and verification.** A shared all-input buffer would raise rebuild peak memory. A shared lock lifetime could make scoped preparation block concurrent readers. The new parity test compares parent and chunk rows, vectors, metadata, source observations and manifest content after replacing a scoped source and rebuilding the same input. It deliberately omits publication timestamps and projection digests, which encode different observations. Existing tests cover drift retries, stale batches, FTS migration, purge, corruption and read-cache inode changes. Run real scoped sync and watch tests and compare lock holds, peak RSS, embedding counts and final visibility using the publication matrix.

## 3. Make the shared search command boundary explicit

[Implementation issue #57](https://github.com/rjtg/nunc-mens/issues/57)

[`render_search`](../src/cli.rs#L837) interprets Clap arguments, validates the date-only path, chooses context behavior, executes ranking, records feedback, and writes multiple output formats. [`serve_search`](../src/cli.rs#L812) parses the same arguments on the socket. The shared path currently requires terminal-facing parser and writer behavior from any future adapter.

1. Introduce a private validated ranked or date-only request in the CLI adapter. Keep parser defaults, per-transport freshness defaults and date evaluation at their current boundaries.
2. Have standalone and socket dispatch call the same request execution. Keep output and diagnostics separate. Preserve feedback recording timing, error handling and report limits.
3. Align a future adapter under [#12](https://github.com/rjtg/nunc-mens/issues/12) with the resulting interface after validating existing consumers.

**Risk and verification.** A request conversion could change parser errors, freshness defaults, output budgeting, or query side effects. An added socket test verifies unchanged stdout, one feedback receipt on stderr, one persisted run, and no query or source text in that store. Existing process tests cover JSON, IDs, Markdown, socket errors and queue limits, and model-free date-only search. Compare byte-for-byte output and the #52 JSON slice, plus unchanged resident and standalone requests on matched fixtures.

## Sequencing and release checks

Start with candidate retrieval before adding correlation evidence. The SQLite issue can proceed independently once realistic lock and memory comparisons are ready. Keep command-boundary changes after the retrieval seam so there is only one migration of the shared search path. Land each step with existing tests and the specific characterization checks. Preserve CLI and durable compatibility, error diagnostics, lock order, and measured behavior.

Use the #52 comparison thresholds for supported microbenchmarks and repeat noisy cases on a quieter host. In the baseline, the 100,000-vector decode case supported a 5.3% CPU difference threshold, while several ranking and formatting cases needed much larger margins. Record both wall and CPU time, and retain representative end-to-end checks for lock, inference, and I/O. Investigate individual regressions before accepting an aggregate result.
