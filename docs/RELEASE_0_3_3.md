# nunc-mens 0.3.3

`nunc search --freshness hits` reports metadata for returned source paths. Each distinct path is checked once and the result includes indexed and current modification time and publication time when available. Existing indexes gain the metadata on reindex. The normal resident default continues to read the published snapshot.

Optional source hooks queue sync work after commits, merges, checkouts, and history rewrites. The watcher coalesces requests. Users running without a watcher can apply them with `nunc sync --queued-git`. The hook installer preserves hooks already installed through Git or another tool.

```sh
cargo install nunc-mens --version 0.3.3 --locked
nunc --version
```

[Git source hooks](CLI.md#git-source-hooks) · [0.3.2 release notes](RELEASE_0_3_2.md)
