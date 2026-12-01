# Resident watcher and freshness benchmark

[#48](https://github.com/rjtg/nunc-mens/issues/48) asks which costs contributed to the previous resident slowdown. The initial isolation run holds the prebuilt SQLite index, registered sources, queries, and E5 model constant. Each mode compares a normal server, a server with its watcher disabled, and a server with both the watcher and query freshness verification disabled. Each response had to match the normal server byte for byte. [Reproduction instructions](../benchmarks/performance/README.md#idle-watcher-and-query-freshness-isolation)

## Unchanged snapshot at 1,000 chunks

The generated fixture contained 1,000 Markdown files and 256 distinct embeddings. There were 36 repeated requests per mode and condition, from three identifiers across three filter scopes and four repeats. First requests and warm misses appear in the raw data outside this table. The watcher performed stamp probes without refreshing SQLite.

| Mode | Resident watcher | Median client time | Median freshness stage | Median ledger hold |
| --- | --- | ---: | ---: | ---: |
| Semantic | On | 24.79 ms | 8.15 ms | 9.64 ms |
| Semantic | Off | 24.92 ms | 8.12 ms | 9.35 ms |
| Semantic | Off, freshness bypassed | 24.87 ms | 0.002 ms | 1.29 ms |
| Keyword | On | 24.98 ms | 8.11 ms | 9.18 ms |
| Keyword | Off | 24.99 ms | 8.12 ms | 9.26 ms |
| Keyword | Off, freshness bypassed | 24.91 ms | 0.001 ms | 1.07 ms |
| Hybrid | On | 24.97 ms | 8.33 ms | 10.43 ms |
| Hybrid | Off | 24.87 ms | 8.07 ms | 10.35 ms |
| Hybrid | Off, freshness bypassed | 24.82 ms | 0.002 ms | 2.14 ms |

Median query ledger wait was about 3 µs and index wait about 1 µs in all nine cells. Bypassing the filesystem check reduced time holding the read ledger lock by roughly eight milliseconds. Client medians stayed near 25 ms, which is consistent with the search socket's 25 ms polling interval. The experiment held the transport constant, so it does not identify the portion attributable to polling. [Raw 1,000-chunk measurements](../benchmarks/performance/results/watcher-isolation-1000-linux-x86_64.jsonl.gz)

## Unchanged snapshot across scales

Client medians are from 12 repeated queries per mode and condition at each larger size. Query filters cover all sources, one directory, and one exact file. The raw files also include first requests, individual phase times, watcher polls, startup latency, and resident peak RSS. All 405 responses across the three larger fixtures matched byte for byte within each query case across conditions. These sample counts are suitable for comparing large stage differences. They provide weak estimates of p95 and p99.

| Chunks | Mode | Watcher on | Watcher off | Watcher off, freshness bypassed | Freshness with watcher off |
| ---: | --- | ---: | ---: | ---: | ---: |
| 10,000 | Semantic | 105.4 ms | 99.7 ms | 25.1 ms | 66.5 ms |
| 10,000 | Keyword | 100.4 ms | 99.7 ms | 24.9 ms | 68.2 ms |
| 10,000 | Hybrid | 100.3 ms | 100.1 ms | 25.3 ms | 68.6 ms |
| 50,000 | Semantic | 425.8 ms | 424.9 ms | 73.8 ms | 348.8 ms |
| 50,000 | Keyword | 390.2 ms | 376.9 ms | 24.8 ms | 352.6 ms |
| 50,000 | Hybrid | 455.4 ms | 435.2 ms | 75.2 ms | 353.2 ms |
| 100,000 | Semantic | 1,624.0 ms | 1,786.2 ms | 150.1 ms | 1,415.1 ms |
| 100,000 | Keyword | 1,787.6 ms | 1,413.1 ms | 33.3 ms | 1,368.8 ms |
| 100,000 | Hybrid | 1,678.5 ms | 1,490.2 ms | 203.7 ms | 1,096.5 ms |

Median query ledger wait stayed within 2–4 µs through 100,000 chunks. Median index wait stayed near 1 µs. Disabling the watcher had a mixed effect across modes. Disabling freshness with the watcher already off removed the largest measured stage. At 100,000 chunks, the ledger read lock remained held across most of the query, even when median waits were negligible. [10k data](../benchmarks/performance/results/watcher-isolation-10000-linux-x86_64.jsonl.gz) · [50k data](../benchmarks/performance/results/watcher-isolation-50000-linux-x86_64.jsonl.gz) · [100k data](../benchmarks/performance/results/watcher-isolation-100000-linux-x86_64.jsonl.gz)

The separate entry-only control indexed 1,000 chunks from 200 memories with no registered external sources. Median freshness was 1.25–1.30 ms across the three modes and both watcher states. Client medians stayed near 25 ms. All 99 responses matched within each query case. The baseline still runs the journal watcher probe when enabled. This control measures the current entry-only path. [Entry-only data](../benchmarks/performance/results/watcher-isolation-journal-linux-x86_64.jsonl.gz)

## Batch update with queued readers

A separate fixture held 419 chunks from source files with 1–16 headings. The batch changed one file, added one, and deleted one. Unchanged explicit reindex held the ledger for 4.56 ms, embedded nothing, and spent 1.98 seconds in the command overall. The changed reindex embedded two chunks and deleted two. In the deliberate overlap trial, the harness held a shared index lock until four socket clients were queued behind the reindex's exclusive ledger lock.

- The writer waited 305.46 ms for the injected index lock, held the index lock 40.64 ms, and held the ledger lock 346.14 ms. Within the write, snapshot read took 4.16 ms, passage embedding 21.53 ms, and SQLite commit 0.15 ms.
- The first serviced query waited 328.17 ms for the ledger. The other requests waited in the resident queue and all four returned the same complete new revision. Their pre-update counterpart returned the complete old revision.
- The single-client trial waited 331.30 ms for the ledger and observed the complete new revision in 343.84 ms of client time. [Single-client data](../benchmarks/performance/results/watcher-sync-one-linux-x86_64.jsonl)
- With watcher-driven publication on the same fixture, 124 requests returned the coherent old revision with a stale warning and four returned the new revision. The first client saw the change 4.07 seconds after the batch. Maximum observed ledger wait was 3.81 µs in that run. Timing includes polling and the watcher session's model initialization.

The explicit contention numbers contain an intentional delay. The experiment demonstrates how one ledger wait can delay other clients behind the single resident worker. It does not estimate ordinary contention frequency. Moving preparation and inference outside the exclusive lock could reduce writer hold when active, provided the final publication revalidates the prepared revisions. It would leave the independent query freshness cost. The experiment has no prepare-before-lock prototype. [Explicit overlap data](../benchmarks/performance/results/watcher-sync-four-linux-x86_64.jsonl) · [Watcher publication data](../benchmarks/performance/results/watcher-sync-watcher-linux-x86_64.jsonl)

## What remains

Add repeated edit bursts, continuous edits, and fault or retry observations. Expand the active update runs across modes and scopes with enough repeats for tail estimates. The unchanged and active samples inform [#47](https://github.com/rjtg/nunc-mens/issues/47) and [#49](https://github.com/rjtg/nunc-mens/issues/49). Test a short-lock prototype when available and measure it separately from the benchmark's induced wait.
