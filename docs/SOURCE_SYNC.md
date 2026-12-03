# Source synchronization

## Current boundaries

The active ledger governs memory visibility. Capture writes a durable Markdown entry under the ledger lock. FIFO delivery acknowledges transport, and the server persists complete frames. The whole-repository watcher and explicit reindex reconcile journal entries and registered sources. Searches share the ledger and index locks while obtaining a consistent projection, then compare registered inputs against the published manifest. The idle benchmarks attributed most of the large narrow-query latency to this independent freshness check. Coordinated source publication also showed that a blocked resident request can delay requests behind it. [Isolation benchmark](BENCHMARK_WATCHER.md)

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

## Next stages

- Use journal recovery as an independent lane in unscoped watching. Keep model-free capture and recoverable pending entries independent of external scheduling.
- Keep external-source detection and scheduling separate from publication. Prototype a bounded polling scheduler with a quiet interval, maximum age of pending edits, and count and byte thresholds. Aggregate repeated edits by path. Use the existing manifest discovery to catch missing paths, renames, Git eligibility changes and missed polls. Clear pending work after successful publication. An empty source registry requires no external-source watcher.
- Add a resident search policy for reading the latest published external snapshot. Preserve the existing journal visibility rules and explicit freshness diagnostics. Measure optional hit-only checks separately from publication. [Freshness and hook issue](https://github.com/rjtg/nunc-mens/issues/49)
- Compare thresholds on the existing benchmark fixtures across scales, idle polls, sustained edits and overlapping search. Record freshness lag and p50/p95/p99 as well as model time, lock wait and hold, and embeddings computed. Use the results to choose defaults. [Scale harness](../benchmarks/performance/README.md)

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
