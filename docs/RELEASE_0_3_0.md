# nunc-mens 0.3.0

This release expands local search, background reconciliation, and memory maintenance. Markdown and the memory ledger remain the durable records.

- Search supports semantic, keyword, and hybrid retrieval, indexed source scopes, date filters, and search by example. Results can be composed as IDs or budgeted Markdown.
- The foreground watcher follows registered sources. The optional local search socket reuses a model session and query embeddings.
- Capture supports custom YAML fields and optional FIFO metadata. Search can filter those fields before ranking.
- Reindex displays terminal progress. Interactive duplicate review shows full bodies and requires explicit confirmation to forget an entry.
- Opt-in feedback records ranked evidence and explicit judgments locally for offline evaluation. Normal search retains its existing output.

Install the release with:

```sh
cargo install nunc-mens --version 0.3.0 --locked
nunc --version
```

Existing notes and ledgers remain readable. Run `nunc reindex` after upgrading to enable the current index projections, or `nunc reindex --keyword-only` for a model-free keyword index. Use `nunc models download` to prepare the local semantic model when needed. Clients that predate custom YAML fields need an upgrade before reading those entries.

[CLI reference](CLI.md) · [Roadmap](ROADMAP.md) · [Dogfooding and verification](DOGFOODING.md)
