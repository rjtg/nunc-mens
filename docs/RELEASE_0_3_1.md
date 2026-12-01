# nunc-mens 0.3.1

This release adds opt-in profiling for resident search and source indexing. It reports ledger and index lock waits and holds separately and can correlate them with snapshot reads, chunking, embedding, and SQLite commit. The profiling feature emits measurements on stderr. The default executable keeps its existing search and freshness behavior.

The published benchmarks compare watcher and freshness costs from 1,000 to 100,000 chunks. They also verify coherent results during source updates, concurrent reads, and recovery after a missing model. On the unchanged 100,000-chunk exact-file fixture, the keyword query's p99 was 838 ms with the watcher off and 25 ms when the benchmark also bypassed freshness verification. [Benchmark report](BENCHMARK_WATCHER.md)

The design for a future retrieval benchmark specifies how to compare document rank and delivered evidence independently. It covers chunk boundaries, context expansion, multilingual embeddings, QMD and equal output budgets. [Evidence benchmark design](BENCHMARK_EVIDENCE_PLAN.md)

```sh
cargo install nunc-mens --version 0.3.1 --locked
nunc --version
```

Existing journals and indexes work with this release. [0.3.0 release notes](RELEASE_0_3_0.md)
