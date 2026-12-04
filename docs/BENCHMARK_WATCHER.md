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

### Exact-file latency tails

The 100,000-chunk exact-file keyword trial repeated the same request 100 times per condition after one first request. The table uses nearest-rank percentiles. All responses matched across conditions.

| Condition | Minimum | p50 | p95 | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: | ---: |
| Watcher on | 732.9 ms | 756.4 ms | 803.5 ms | 827.1 ms | 862.2 ms |
| Watcher off | 747.2 ms | 760.7 ms | 816.4 ms | 837.7 ms | 843.7 ms |
| Watcher off, freshness bypassed | 23.9 ms | 24.9 ms | 25.2 ms | 25.3 ms | 25.5 ms |

Median freshness was 731.8 ms with the watcher active and 742.0 ms with it disabled. The two distributions overlap. The trial establishes the cost of checking the full source snapshot for this narrow query. Its p99 describes this run and workload. [Exact-file tail data](../benchmarks/performance/results/watcher-isolation-tail-linux-x86_64.jsonl.gz)

### Published-snapshot policy

The same unchanged 100,000-chunk fixture was used to compare the shipping resident default with explicit `--freshness full`. Each condition ran one first request and ten repeats of an exact-file keyword query. The same optimized binary served all requests. All 44 responses were byte-identical.

| Watcher | Policy | Warm median | Warm maximum |
| --- | --- | ---: | ---: |
| On | Full | 744.0 ms | 794.0 ms |
| Off | Full | 767.7 ms | 792.0 ms |
| Off | Published snapshot | 24.9 ms | 26.2 ms |
| Off | Profiling bypass | 24.8 ms | 25.8 ms |

With the watcher disabled, the full freshness stage took a median 748.1 ms. The default resident policy emitted no freshness stage and needed no profiling bypass. This isolated trial measures a narrow query against an already published snapshot. It does not measure source publication lag. [Published-snapshot data](../benchmarks/performance/results/published-snapshot-100000-linux-x86_64.jsonl.gz)

### Opt-in explicit publication

The 0.3.2 binary repeated the unchanged exact-file keyword trial at four sizes. The production column used `serve --no-watcher` with resident freshness defaults. Each condition had five repeats, or ten at 100,000 chunks. Conditions produced byte-identical output for each fixture.

| Chunks | Watcher on, full check | Watcher off, full check | `--no-watcher`, published snapshot |
| ---: | ---: | ---: | ---: |
| 1,000 | 24.9 ms | 24.9 ms | 24.9 ms |
| 10,000 | 99.1 ms | 99.2 ms | 24.9 ms |
| 50,000 | 375.9 ms | 395.0 ms | 25.1 ms |
| 100,000 | 756.3 ms | 754.2 ms | 24.8 ms |

In the 419-chunk change fixture, four concurrent clients per run overlapped a full explicit reindex after one file was edited, one added and one deleted. The harness delayed the writer for 300 ms by holding a shared index lock to coordinate overlap. All queued queries returned a complete new snapshot. Each trial embedded two chunks and deleted two. The median client times were 344.6 ms for keyword, 350.1 ms for semantic, 343.7 ms for hybrid and 339.7 ms for exact-file hybrid. The small sample and injected wait limit these measurements to the controlled overlap workload. [Raw scale and overlap data](../benchmarks/performance/results/explicit-publication-linux-x86_64.jsonl.gz)

### Hit-only metadata checks

The watcherless socket served a 1,000-file keyword fixture. Each result came from a different file. The runner alternated `off` and `hits`, with ten warm measurements per limit and policy on each filesystem. All 88 policy pairs matched in ordering, scores and hit content. The filesystem label is from `stat -f`. The SQLite index lived on tmpfs in both trials.

| Source filesystem | Distinct hit paths | Client median, off | Client median, hits | Post-read stat and report median |
| --- | ---: | ---: | ---: | ---: |
| tmpfs | 1 | 25.0 ms | 25.0 ms | 0.02 ms |
| tmpfs | 10 | 24.8 ms | 25.2 ms | 0.07 ms |
| tmpfs | 100 | 23.3 ms | 24.8 ms | 0.58 ms |
| tmpfs | 1,000 | 44.3 ms | 63.7 ms | 5.83 ms |
| ext2/ext3 | 1 | 24.8 ms | 24.9 ms | 0.04 ms |
| ext2/ext3 | 10 | 24.7 ms | 25.0 ms | 0.13 ms |
| ext2/ext3 | 100 | 23.2 ms | 25.1 ms | 0.82 ms |
| ext2/ext3 | 1,000 | 43.0 ms | 64.7 ms | 7.45 ms |

The client figure includes database lookups, formatting and socket transfer. The profiled freshness stage covers the filesystem checks after releasing the index read lock and the assembly of the report. The fixture and operating-system caches were warm. [Raw measurements](../benchmarks/performance/results/hit-freshness-linux-x86_64.jsonl.gz)

### Git-triggered publication

The resident watcher published six consecutive changes to one registered file through the post-commit queue. Median Git time was 14.0 ms with the hook and 4.7 ms for a control commit without hooks. All six changes became visible through the search socket. Median visibility lag after Git returned was 1.99 seconds. The first request took 3.89 seconds with a cold model. Median scoped preparation, embedding, and SQLite commit times were 1.90 ms, 8.73 ms, and 0.07 ms. The two-second watcher poll and client polling are included in visibility lag. This trial measures one small source file on the local filesystem. [Raw measurements](../benchmarks/performance/results/git-source-sync-linux-x86_64.jsonl.gz)

## Batch update with queued readers

A separate fixture held 419 chunks from source files with 1–16 headings. The batch changed one file, added one, and deleted one. Unchanged explicit reindex held the ledger for 4.26 ms, embedded nothing, and took 1.96 seconds overall. The changed reindex embedded two chunks and deleted two. In the deliberate overlap trial, the harness held a shared index lock until four socket clients were queued behind the reindex's exclusive ledger lock.

- The writer waited 303.52 ms for the injected index lock, held the index lock 45.81 ms, and held the ledger lock 349.36 ms. Within the write, snapshot read took 3.48 ms, layout 0.49 ms, passage embedding 26.65 ms, and SQLite commit 0.15 ms. The raw phase windows confirm that all four client requests overlapped each phase.
- The first serviced query waited 330.06 ms for the ledger. The other requests waited in the resident queue and all four returned the same complete new revision. Their pre-update counterpart returned the complete old revision.
- The single-client trial waited 332.38 ms for the ledger and observed the complete new revision in 349.81 ms of client time. [Single-client data](../benchmarks/performance/results/watcher-sync-one-linux-x86_64.jsonl)
- With watcher-driven publication on the same fixture, 116 requests returned the coherent old revision with a stale warning and four returned the new revision. The first client saw the change 4.07 seconds after the batch. Maximum observed ledger wait was 12.32 µs. The resident process consumed 2.41 CPU-seconds, including watcher model initialization and the polling queries.
- Starting with an absent model cache left the old snapshot readable with a stale warning and emitted an indexing diagnostic. Restarting with the prepared model published the complete pending batch. [Recovery data](../benchmarks/performance/results/watcher-sync-recovery-linux-x86_64.jsonl)

The explicit contention numbers contain an intentional delay. The experiment demonstrates how one ledger wait can delay other clients behind the single resident worker. It does not estimate ordinary contention frequency. [Explicit overlap data](../benchmarks/performance/results/watcher-sync-four-linux-x86_64.jsonl) · [Watcher publication data](../benchmarks/performance/results/watcher-sync-watcher-linux-x86_64.jsonl)

## Single-file edits and sustained changes

Four resident clients queried the same file during a single atomic replacement, 12 replacements in three bursts, and 24 replacements at 200 ms intervals. No query returned a partial source or reverted to an earlier generation after a completed query batch. The table measures from the final observed generation's write to its first returned result. The first watcher refresh incurred the model's cold startup.

| Pattern | Bytes written | Generations observed | Successful watcher commits | Final generation lag | Resident CPU |
| --- | ---: | --- | ---: | ---: | ---: |
| Single | 63 | 1 | 1 | 4.04 s | 2.31 s |
| Bursts | 756 | 8, 12 | 2 | 1.36 s | 2.48 s |
| Continuous | 1,512 | 21, 24 | 2 | 1.59 s | 2.59 s |

Intermediate generations can be missed between watcher polls, indexing, and query samples. This is measured observation, not an assurance that every edit was queued or separately published. [Single-edit data](../benchmarks/performance/results/watcher-churn-single-linux-x86_64.jsonl.gz) · [Burst data](../benchmarks/performance/results/watcher-churn-bursts-linux-x86_64.jsonl.gz) · [Continuous-edit data](../benchmarks/performance/results/watcher-churn-continuous-linux-x86_64.jsonl.gz)

## Implications for synchronization

Adaptive batching can reduce repeated publication during churn. The watcher already publishes some intermediate states and skips others through its polling cadence. Use workload and lag measurements when tuning an explicit debounce and maximum delay. Moving snapshot preparation and inference outside the exclusive lock could reduce writer hold when active if the final publication revalidates the prepared revisions. It would leave the independent query freshness cost. The benchmark has no prepare-before-lock prototype. When [#47](https://github.com/rjtg/nunc-mens/issues/47) produces one, compare it with these fixtures. [#49](https://github.com/rjtg/nunc-mens/issues/49) can use the exact-file baseline to measure bounded hit validation separately.

The active measurements are individual Linux trials with a small varied source fixture, artificial overlap for the explicit lock, and keyword readers. They do not establish active-update tail latency at 100,000 chunks or behavior on other filesystems. The idle matrix covers all three modes and filter scopes at every tested scale.
