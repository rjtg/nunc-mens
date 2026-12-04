# nunc-mens 0.3.5

The component benchmark measures 14 deterministic Rust workloads covering cosine scoring, vector decoding, hashing, structural Markdown, shortlist ranking, hybrid fusion, and JSON output. It records thread CPU time, wall time, and process memory, with a repeated same-binary control for identifying timing noise.

The benchmark runs from a source checkout with the standard Rust test harness and the Python reporting script. See the [baseline and reproduction instructions](BENCHMARK_COMPONENTS.md).

```sh
cargo install nunc-mens --version 0.3.5 --locked
nunc --version
```

[0.3.4 release notes](RELEASE_0_3_4.md)
