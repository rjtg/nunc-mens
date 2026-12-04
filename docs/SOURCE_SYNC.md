# Source synchronization

## Current boundaries

The active ledger governs memory visibility. Capture writes a durable Markdown entry under the ledger lock. FIFO delivery acknowledges transport, and the server persists complete frames. The whole-repository watcher and explicit reindex reconcile journal entries and registered sources. Searches share the ledger and index locks while obtaining a consistent projection. Full freshness checking also compares registered inputs against the published manifest. The idle benchmarks attributed most of the large narrow-query latency to this independent check. Coordinated source publication showed that a blocked resident request can delay requests behind it. [Isolation benchmark](BENCHMARK_WATCHER.md)

## Scoped publication

`nunc sync` and `nunc watch --source` use one scoped index service. Explicit file selections use exact equality. Directory and watcher paths use component-aware containment. Git selects tracked worktree differences against a resolved commit, then applies the exact file mechanism. Git rename detection is disabled for selection so the old path can be pruned and the current destination published. Source discovery applies the existing Git and standalone ignore rules. Missing paths can remove previous index rows and a symlink is never read as source text.

1. Read the baseline manifest under the shared index lock and capture the SQLite connection's data version and the index file identity.
2. Enumerate the selection and collect changed paths using the usual secure source reader. Chunk changed bodies and compute or reuse vectors outside the write locks. Repeat the path enumeration after preparation to catch membership changes and file moves.
3. Acquire the ledger then index write locks. Verify the baseline index file identity and data version, configuration, and observed changed-path stamps. If there is a conflict, retry once from the latest state. An unstable file or a second conflict produces an actionable error. A watcher can try again on its next pass.
4. Commit new rows, remove obsolete chunks in the affected parents, and publish the new manifest in one SQLite transaction. When no index exists, build the selected projection in a temporary SQLite file outside the write locks and atomically publish it. Pre-existing partial indexes and full reindex retain their existing reader contract.

The source filesystem has independent writers. Revalidation establishes an observed revision before publication, and edits racing after that point can be detected by the next sync or search freshness check. SQLite retains the previous projection after an interrupted transaction. Staging and publication modify only disposable index files. Out-of-scope rows and manifest records come from the verified baseline.

## Journal publication

After the first reindex, direct capture and the FIFO server stage just the saved memory against the current projection. They share the prepared-row writer with scoped source publication. The stage uses the indexed mode, including offline chunking for keyword-only indexes. It preserves the source and unrelated journal records from the validated baseline. Publication rechecks the note and tombstone under the ledger lock. A semantic projection with an unavailable model keeps its previous state. The saved Markdown remains available to reindex. FIFO clients continue to acknowledge transport first.

`sync --journal` and `watch --journal` use the same staged writer for a journal-wide recovery pass. A pass compares note stamps and published summary state, stages changed revisions, and removes obsolete journal rows. It verifies the changed files and current ledger before committing the new projection. Tombstoned files are eligible for cleanup and cannot return to search. A fresh journal projection uses offline keyword mode when the model is unavailable. The source manifest and all source rows are preserved.

Consolidation and bounded Git imports use journal recovery after writing their durable state. Larger imports can be published with `sync --journal` in a separate step.

## Scheduling and search

- Journal recovery and source scheduling run as separate passes. The source pass compares the durable projection with current paths and metadata, using one fingerprint for the outstanding paths and their observed revisions. Repeated edits reset the quiet interval and keep the first observation time. The scheduler clears an outstanding batch after publication or after the paths match the index again. The defaults are two seconds quiet, six seconds maximum pending age, eight files and 128 KiB estimated by file sizes.
- Resident searches read the last committed projection by default and always apply live journal visibility rules. Use `--freshness full` for full-tree warnings or `--freshness hits` for metadata hints on returned paths. Optional Git hooks queue scoped publication requests through the same index path. [Freshness and hook issue](https://github.com/rjtg/nunc-mens/issues/49)

The explicit-publication workflow uses `serve --search-socket --no-watcher`, `sync` or `reindex`, and the revision in search explanations. It disables the periodic journal and source workers, retains inline capture, and uses the same durable state and transaction boundaries. [CLI contract](CLI.md#explicit-publication)

## Scoped watcher comparison

Three paired trials compared the released 0.3.1 watcher with staged publication using the same baseline fixture and a 19,971-byte replacement for one source. The keyword result was byte-identical in each pair. The timings are medians, including shared probe time in the reported lock holds.

| Stage | 0.3.1 | Staged publication |
| --- | ---: | ---: |
| Ledger lock held | 6,044.35 ms | 7.63 ms |
| Index lock held | 6,042.47 ms | 6.34 ms |
| Passage embedding | 6,024.83 ms | 5,342.83 ms |
| SQLite commit | 0.37 ms | 0.29 ms |
| Whole watcher cycle | 7,911.62 ms | 7,192.32 ms |

This comparison isolates one scope on one host. It measures the lock reduction during an inference-heavy update. The adaptive scheduler and latency across larger corpora need separate trials. [Raw measurements](../benchmarks/performance/results/source-scoped-linux-x86_64.jsonl)

## Adaptive watcher trials

The profiling build ran 48 source replacements at 200 ms intervals while four keyword clients queried the changed file. On the varied 419-chunk fixture, immediate submission published four revisions. Adaptive submission published one. It reduced the number of embedded chunks from four to one. The final revision appeared 0.73 seconds after the last edit with immediate submission and 0.71 seconds with adaptive submission. Both single runs served 316 requests. Their p95 client latencies were 42.35 ms and 41.08 ms, respectively. Intermediate revisions may be coalesced under the adaptive policy. [Reproduction and raw measurements](../benchmarks/performance/README.md#adaptive-watcher-trials)

The same sustained workload used the scale fixtures below. Each row is a single run with the adaptive policy. Client latencies are in milliseconds. Final visibility is elapsed seconds from writing the final revision to the first response containing it.

| Chunks | Queries | Client p50 | p95 | p99 | Final visibility | Source commits |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 236 | 52.67 | 75.67 | 80.74 | 0.66 s | 1 |
| 10,000 | 104 | 278.71 | 444.71 | 453.96 | 4.02 s | 2 |
| 50,000 | 28 | 1,457.54 | 2,339.54 | 2,451.94 | 3.49 s | 1 |
| 100,000 | 16 | 3,259.60 | 5,303.26 | 5,303.26 | 5.28 s | 1 |

Every trial validated the observed generations and completed with the final revision visible. Each commit embedded one changed chunk. At 100,000 chunks, the publication cycle took 6.22 seconds, including model startup and source discovery. The ledger lock wait was 71.09 ms and the hold was 87.30 ms. The raw records also include index-lock timings, query counts, phase windows, and client startup cost. The 100,000-chunk p95 and p99 are the observed maximum. These trials support having a batching window for sustained edits. A broader threshold sweep and a repeat of the large-scale latency measurements would characterize the trade-off more precisely. [100,000-chunk run](../benchmarks/performance/results/adaptive-sustained-100000-linux-x86_64.jsonl.gz)

### Threshold comparison

The 1,000-chunk fixture compared three threshold sets. Four standalone keyword clients queried the published index throughout each edit workload. All runs returned the expected final revision. The benchmark used a separate foreground watcher and the cache prepared for local inference.

| Policy | Quiet | Maximum age | Files | Estimated bytes |
| --- | ---: | ---: | ---: | ---: |
| Responsive | 2 s | 4 s | 4 | 64 KiB |
| Default | 2 s | 6 s | 8 | 128 KiB |
| Economy | 4 s | 8 s | 16 | 256 KiB |

| Pattern | Responsive lag / embeddings | Default lag / embeddings | Economy lag / embeddings |
| --- | ---: | ---: | ---: |
| Six-file bursts | 0.37 s / 2 | 6.74 s / 2 | 6.68 s / 2 |
| Bursts with a 96 KiB companion | 2.28 s / 2 | 5.72 s / 2 | 7.19 s / 2 |
| Sustained single-file updates | 2.77 s / 2 | 1.82 s / 1 | 2.88 s / 1 |

All burst runs committed once. The responsive case committed twice under sustained edits and embedded two versions of the same file. The default retains its current thresholds to keep one sustained publication while bounding the extra wait for small batches. The faster burst results show where explicit sync can help callers waiting for a changed file. This is a one-host comparison with one trial per cell and includes cold model startup. [Raw threshold data](../benchmarks/performance/results/watcher-thresholds-1000-linux-x86_64.jsonl.gz)

### Publication workload matrix

Each condition used four standalone keyword clients with `--freshness off` and an exact-file scope. Foreground watcher trials used the default scheduler. For explicit publication, a separate process ran `sync --source-file` while the foreground server ran with `--no-watcher`. These trials complement the [resident idle comparison](BENCHMARK_WATCHER.md#opt-in-explicit-publication) and the separate [controlled socket overlap trials](BENCHMARK_WATCHER.md#batch-update-with-queued-readers).

| Chunks | Workload | Queries | p50 ms | p95 ms | p99 ms | Final visibility | Publication time |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | Bursts | 312 | 13.76 | 60.71 | 109.83 | 4.80 s | 3.42 s |
| 1,000 | Continuous | 328 | 16.73 | 111.42 | 145.14 | 7.29 s | 5.69 s |
| 1,000 | Explicit | 108 | 14.46 | 49.20 | 113.14 | 3.22 s | 3.32 s |
| 10,000 | Bursts | 348 | 14.84 | 78.85 | 127.37 | 6.44 s | 4.32 s |
| 10,000 | Continuous | 384 | 15.35 | 96.01 | 115.51 | 8.33 s | 5.58 s |
| 10,000 | Explicit | 100 | 14.02 | 18.15 | 23.18 | 2.81 s | 2.98 s |
| 50,000 | Bursts | 456 | 15.17 | 129.51 | 154.15 | 10.68 s | 8.33 s |
| 50,000 | Continuous | 484 | 17.92 | 103.79 | 120.67 | 11.72 s | 8.09 s |
| 50,000 | Explicit | 136 | 19.16 | 102.56 | 136.57 | 4.46 s | 4.69 s |
| 100,000 | Bursts | 496 | 16.83 | 113.36 | 148.70 | 12.33 s | 11.18 s |
| 100,000 | Continuous | 728 | 16.25 | 114.13 | 150.38 | 20.31 s | 12.57 s |
| 100,000 | Explicit | 156 | 17.80 | 100.32 | 112.22 | 5.08 s | 5.32 s |

Each of the 12 trials published once and embedded one chunk. All 4,036 queries returned valid revisions, and each trial included reads that overlapped the publication cycle. Final visibility measures from the last edit to the first response containing it. Publication time includes the successful cycle's preparation and cold model startup. Readers can observe the committed revision while publication reporting finishes.

The 100,000-chunk continuous trial recorded 259.11 ms of publisher ledger hold and a 222.60 ms maximum reader ledger wait. The explicit file sync recorded 132.12 ms of publisher ledger hold and a 57.42 ms maximum reader ledger wait. The profiled read and write lock timings, preparation stages, and embedding work are in the raw data. The results characterize this workload on one host. [Raw matrix](../benchmarks/performance/results/watcher-publication-matrix-linux-x86_64.jsonl.gz)
