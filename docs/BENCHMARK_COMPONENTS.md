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
