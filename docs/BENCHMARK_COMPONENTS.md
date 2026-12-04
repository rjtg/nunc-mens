# Component performance baseline

The component suite supports comparisons before and after refactoring. It uses deterministic inputs, warms each case, and measures repeated calls to the Rust implementation in release builds. The existing CLI benchmarks remain the reference for complete workflows.

## Coverage and priorities

| Component | Scope and evidence |
| --- | --- |
| Vector scoring and decoding | Measure exact cosine alone and again with SQLite-format BLOB decoding, at 10,000 and 100,000 rows of 384 floats. The [scale profiles](BENCHMARK_SCALE.md#paired-standalone-and-resident-scale-matrix) found a 464 ms median vector-scan stage at 100,000 unfiltered chunks. The component cases isolate math and decoding from SQLite, inference, and eligibility. |
| Structural layout and hashing | Measure CommonMark layout with headings, lists, fences, and Unicode, plus SHA-256 over deterministic 4 and 256 KiB bodies. Layout uses the production offline token spans. The [publication profiles](SOURCE_SYNC.md#publication-workload-matrix) already cover model tokenization, filesystem I/O, and transaction stages. |
| Top-K and hybrid fusion | Run the actual shortlist logic at 10,000 rows with a limit of five and at 100,000 rows with a limit of 100 distinct parents. Fusion measures pairs of 100- and 1,000-row shortlists with half overlap. Candidate preparation happens outside the measured interval. |
| Result serialization | Use real attributed search hits with a reusable byte buffer to measure Serde JSON for five and 100 results. The [context benchmarks](BENCHMARK_QMD.md) and [scale profiles](BENCHMARK_SCALE.md) cover full output paths and transport. |
| SQLite FTS, source filters, inference, index updates, and locks | Use the [scale matrix](BENCHMARK_SCALE.md), [watcher isolation](BENCHMARK_WATCHER.md), and [source publication trials](SOURCE_SYNC.md). These cases depend on query plans, model startup, or process contention. Add a smaller isolated case when a specific change needs it. |

The suite uses a standard Rust test harness with one explicitly ignored test, so the benchmark can call internal code without exposing API or adding dependencies. Criterion would provide calibration, plotting, and richer comparison statistics. A small runner fits the current fixed workload list and matches the repository's existing JSONL measurement tooling. [Criterion](https://github.com/criterion-rs/criterion.rs)

## Run and compare

```sh
python3 -B -m benchmarks.performance.microbench run --offline --output /tmp/nunc-before.jsonl
python3 -B -m benchmarks.performance.microbench report /tmp/nunc-before.jsonl
python3 -B -m benchmarks.performance.microbench run --workspace /path/to/candidate \
  --offline --output /tmp/nunc-after.jsonl
python3 -B -m benchmarks.performance.microbench report /tmp/nunc-before.jsonl /tmp/nunc-after.jsonl
```

Use clean checkouts containing the same benchmark protocol and compare on the same host, toolchain, CPU affinity, and release flags. Omit `--offline` if dependencies need to be fetched. Stop unrelated workloads for timed runs, and alternate the order of whole baseline and candidate runs when results are close. Use repeatable `--case` selections for a focused experiment.

Each default case has three independent processes. Each process runs three warmup batches and 15 measured batches, with multiple operations in a batch for short workloads. The default report uses thread CPU time for the single-threaded component. Use `report --clock wall` to see wall time including preemption. Reported latencies are per operation, using raw batch time divided by the recorded iteration count. p95 and p99 use nearest rank. Throughput divides deterministic work units by median operation time. Linux peak RSS is per process and includes fixture setup and the Rust test runner.

The comparison requires at least two independent runs with matching case, configuration, and fixture shape. A change is a signal only when the median difference exceeds **both 5% and twice the larger run-to-run median spread** and all the independent medians move in the same direction. Inspect the raw tails and repeat a noisy comparison before changing code. Use integration profiles to judge how much a component delta affects the actual command.

For CI, optionally run `--runs 1 --samples 2` as a manual correctness smoke and upload the JSONL. Shared runners can verify that the suite executes and emits valid data. Use a matched, quiet environment for timing comparisons.

## Measured baseline

The optimized test binary was built at `a27ab246c6c8` with Rust 1.98.1 on Linux 6.6.158. The Intel i7-4710MQ host has eight logical CPUs and 15.3 GiB of RAM. Both runs pinned the measurement process to logical CPU 2 using `taskset -c 2`. Each table row pools 45 CPU-time observations across three independent processes. The p99 is the highest batch-normalized sample at that size.

| Case | CPU p50 µs | CPU p95 µs | CPU p99 µs | Units/s | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| cosine-100k | 90,100.47 | 191,617.77 | 279,969.24 | 1,109,872 vectors | 158.0 |
| cosine-10k | 9,713.07 | 40,856.55 | 57,596.87 | 1,029,541 vectors | 25.9 |
| decode-cosine-100k | 113,437.49 | 144,376.62 | 248,492.76 | 881,543 vectors | 157.9 |
| decode-cosine-10k | 11,136.07 | 13,300.85 | 14,360.38 | 897,983 vectors | 26.1 |
| fusion-100 | 99.40 | 477.57 | 729.28 | 2,012,057 candidates | 33.1 |
| fusion-1000 | 1,470.46 | 5,473.03 | 7,227.90 | 1,360,120 candidates | 45.4 |
| hash-256k | 1,585.19 | 4,122.55 | 5,228.89 | 165,370,627 bytes | 24.1 |
| hash-4k | 25.04 | 35.65 | 52.41 | 163,558,445 bytes | 24.1 |
| json-100 | 280.07 | 1,764.53 | 2,963.77 | 357,059 hits | 24.1 |
| json-5 | 8.42 | 50.95 | 78.16 | 593,807 hits | 24.1 |
| layout-256k | 4,984.84 | 16,225.89 | 24,106.36 | 52,602,530 bytes | 24.1 |
| layout-4k | 80.62 | 174.58 | 756.65 | 52,285,233 bytes | 24.1 |
| top-k-100k-100 | 67,094.11 | 91,115.26 | 102,030.65 | 1,490,444 candidates | 39.9 |
| top-k-10k-5 | 165.21 | 278.87 | 389.82 | 60,527,572 candidates | 24.1 |

The same executable ran the whole suite again as a control. Neither clock classified any of the 14 cases as faster or slower in that comparison. Identical code produced apparent CPU median shifts from −30.3% to +31.8%. Run spread was much lower for decoding and scoring 100,000 vectors than for several layout, ranking, and serialization cases. For the 100,000-vector decode case, the CPU comparison required a 5.3% difference. Several other cases required much larger differences. Use the noisy cases to reproduce workload shape and repeat them on a quieter host before judging small changes.

[Raw baseline](../benchmarks/performance/results/components-baseline-linux-x86_64.jsonl.gz) · [Raw same-binary control](../benchmarks/performance/results/components-control-linux-x86_64.jsonl.gz)

## Ranked candidate extraction

The [#55 extraction](REFACTORING_PLAN.md#1-separate-ranked-candidate-retrieval-from-result-assembly) reused the top-K and fusion implementations. The targeted comparison used the 0.3.6 source baseline and a distinct optimized test binary built from the candidate. Both ran on logical CPU 2, using three processes and 15 batches per case.

| Case | Candidate median CPU change | Required difference | Same-binary change |
| --- | ---: | ---: | ---: |
| fusion-100 | −25.5% | 75.3% | −10.6% |
| fusion-1000 | −0.9% | 61.4% | +29.8% |
| top-k-100k-100 | −16.2% | 124.9% | +48.3% |
| top-k-10k-5 | −10.0% | 150.5% | +24.8% |

All four cases were inconclusive under the existing signal rule. The same-binary control shifted by up to 48.3%. These trials establish workload coverage and the observed noise floor. [Baseline samples](../benchmarks/performance/results/candidate-collection-micro-before-linux-x86_64.jsonl.gz) · [Candidate samples](../benchmarks/performance/results/candidate-collection-micro-after-linux-x86_64.jsonl.gz) · [Control samples](../benchmarks/performance/results/candidate-collection-micro-control-linux-x86_64.jsonl.gz)

The resident comparison used a single 1,000-chunk index, the pinned E5-small model, and release builds with `search-profile`. Each pass alternated the order of baseline and candidate across three trials on CPUs 4 and 5. The watcher and freshness checks were disabled. Each mode used the `SPW-000000` query, two warmup requests, and ten recorded requests per trial. Every recorded request returned identical JSON, and the timed requests reused the resident query vector in vector modes.

| Mode and stage | First baseline ms | First candidate ms | Repeat baseline ms | Repeat candidate ms |
| --- | ---: | ---: | ---: | ---: |
| Semantic vector scan | 4.878 | 8.128 | 5.752 | 4.628 |
| Keyword scan | 1.353 | 1.253 | 0.916 | 1.364 |
| Hybrid vector scan | 8.070 | 6.244 | 4.898 | 5.869 |
| Hybrid keyword scan | 1.522 | 1.252 | 0.880 | 1.087 |
| Hybrid fusion | 0.137 | 0.097 | 0.076 | 0.083 |

Values are pooled wall-time medians. Each displayed stage changed direction on the repeat, so the comparisons did not establish a performance change. [First pass](../benchmarks/performance/results/candidate-collection-resident-linux-x86_64.jsonl.gz) · [Repeat](../benchmarks/performance/results/candidate-collection-resident-repeat-linux-x86_64.jsonl.gz)
