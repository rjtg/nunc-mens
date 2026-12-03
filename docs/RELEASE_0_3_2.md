# nunc-mens 0.3.2

Resident search reads the last published projection by default. `--freshness full` restores full validation and stale warnings. Standalone search continues to validate by default. Search explanations now include the published index revision.

For an explicit edit-and-publish workflow, start `nunc serve --search-socket --no-watcher`. Publish changed registered paths with `nunc sync`, or refresh the entire projection with `nunc reindex`. The usual server still watches. Both server modes accept FIFO captures.

Journal recovery runs independently from registered sources. New captures publish directly into a compatible local index, and pending journal edits can be reconciled with `nunc sync --journal`. The default watcher coalesces small source updates before indexing them.

At 100,000 chunks, the exact-file keyword benchmark measured a 24.8 ms warm median with `--no-watcher` and the default resident policy, compared with 754.2 ms with the watcher off and full freshness validation. All 44 responses matched. [Benchmark report](BENCHMARK_WATCHER.md#opt-in-explicit-publication)

```sh
cargo install nunc-mens --version 0.3.2 --locked
nunc --version
```

[Explicit publication](CLI.md#explicit-publication) · [0.3.1 release notes](RELEASE_0_3_1.md)
