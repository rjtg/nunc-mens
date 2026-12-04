# nunc-mens 0.3.4

The source-sync milestone now has a threshold comparison and a workload matrix from 1,000 to 100,000 indexed chunks. It measures read latency during burst edits, sustained edits, and explicit scoped publication. The profiling build can compare the current scheduler with faster and more conservative presets.

The default watcher still waits for two seconds of quiet or a maximum observed batch age of six seconds. Eight files or 128 KiB of estimated source changes can trigger early publication. The faster preset reduced lag in the measured burst workloads and performed extra embedding work during continuous edits. Use explicit `nunc sync` when a caller needs to publish a selected scope immediately.

```sh
cargo install nunc-mens --version 0.3.4 --locked
nunc --version
```

[Source-sync results](SOURCE_SYNC.md#threshold-comparison) · [0.3.3 release notes](RELEASE_0_3_3.md)
