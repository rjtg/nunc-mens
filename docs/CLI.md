# CLI reference

| Command | Behavior |
| --- | --- |
| `nunc init [--source PATH]...` | Creates local storage and initializes config. |
| `nunc log [--tag TAG]... [--repo LABEL] TEXT...` | Saves a durable Markdown file and prints its ID and path. |
| `nunc log [--tag TAG]... [--repo LABEL] --stdin` | Reads a note from redirected stdin through EOF and saves it directly. |
| `nunc TEXT...` | Shorthand for `log` when the first argument is ordinary text and does not name a command. |
| `nunc write [--meta KEY=VALUE]... TEXT...` or `nunc write [--meta KEY=VALUE]... --stdin` | Queues ordinary capture via a live FIFO or saves directly. Metadata-bearing writes always save directly. |
| `nunc serve [--boundary TOKEN] [--search-socket] [--source PATH]...` | Runs the foreground FIFO and refreshes the index from local files. |
| `nunc watch [--source PATH\|--journal]` | Reconciles local inputs in the foreground with status on stderr. |
| `nunc duplicates [ID] [--threshold N] [--limit N] [--exact] [--raw] [--json\|--forget-ids\|--interactive]` | Reviews duplicate groups or emits verified cleanup candidates. |
| `nunc short [--max-tokens N] [--json\|--ids]` | Lists short active memories for manual review. |
| `nunc diff OLD NEW` | Compares the original Markdown bodies of two selected memories. |
| `nunc git ingest\|import\|sync\|hook` | Captures selected commit history or manages the post-commit hook. |
| `nunc consolidate candidates\|apply\|undo` | Retrieves full candidate entries, commits an external summary, or undoes an archive. |
| `nunc archive ID... [--dry-run] [--json]` | Hides selected memories and keeps their Markdown. |
| `nunc unarchive ID... [--dry-run] [--json]` | Restores manually archived memories. |
| `nunc forget ID... [--dry-run\|--yes] [--json]` | Deletes only the specified entries after warning about dependencies. |
| `nunc reindex [--full] [--keyword-only] [--no-progress] [--source PATH]...` | Reconciles changes or publishes a separately staged full rebuild. |
| `nunc sync --source-file FILE\|--source-dir DIR\|--from-git-commit REV\|--journal [--json]` | Reconciles selected sources or the journal. |
| `nunc search [QUERY...\|--similar-to ID_OR_FILE] [--filter KEY=VALUE]... [--server] [--mode semantic\|keyword\|hybrid] [--yesterday\|--date DATE\|--since DURATION\|--from START --to END] [--limit N] [--max-tokens N] [--json\|--ids\|--format markdown] [--type memory\|source] [--source PATH]... [--source-file FILE]...` | Searches by text or example, or lists original events for a time filter. |
| `nunc timeline [--yesterday\|--date DATE\|--since DURATION\|--from START --to END] [--group-by day\|topic] [--entry-kind KIND] [--around ID --window DURATION] [--json\|--ids] [--raw]` | Lists recorded activity or finds neighboring records around a known ID. |
| `nunc topics [--yesterday\|--since DURATION\|--around ID --window DURATION] [--threshold N] [--json\|--ids] [--raw]` | Groups recorded activity using existing indexed embeddings. |
| `nunc models download` | Explicitly downloads and validates the pinned model and tokenizer. |
| `nunc status` | Shows repository, server, sources, cache, and index paths. |
| `nunc doctor` | Also compares index freshness against the current repository snapshot. |

Positional capture and query words are joined with spaces. Use `nunc log -- TEXT` for text beginning with a hyphen or matching a subcommand. For exact multiline capture use `--stdin` with piped input. Notes must be nonblank UTF-8, contain no NUL and fit within 256 KiB. `--repo` sets a metadata label, with the Git worktree basename as the default when available.

After you initialize an index with `nunc reindex`, direct capture publishes the new note to that index before printing `Saved`. A keyword-only index can publish without a model. A semantic index uses the cached model and can take time to load it for a standalone write. If publication fails, capture still prints the durable receipt and reports pending indexing on stderr. Run `nunc reindex` to catch up once the problem is resolved. Publication of a note uses the last indexed versions of registered sources.

For FIFO capture, client stdout still says `Queued for FIFO delivery` after transport. The server persists and attempts publication before logging its own `Saved` line. The foreground server can reuse its loaded model.

## Scope and configuration

The Git worktree root is discovered from the invocation directory. Outside Git, the current directory is the standalone root. `NUNC_REPO_ROOT` is an optional explicit root directory.

`init`, `serve`, and `reindex` accept repeatable literal repository-relative source paths. A supplied list replaces the registered list in `.nunc/config.toml`. Without flags these commands retain the current list. To clear it, save `sources = []` in that config. Source registration on `reindex` persists before inference, so a missing model can leave a new source list pending. Sources are scanned as read-only text. See [source selection](REPO_FIFO.md#source-selection).

```toml
sources = ["docs", "src", "AGENTS.md"]
```

| Setting | Default |
| --- | --- |
| `NUNC_STATE_DIR` | `$XDG_STATE_HOME/nunc-mens` or `~/.local/state/nunc-mens` |
| `NUNC_MODEL_CACHE_DIR` | `$XDG_CACHE_HOME/nunc-mens/models` or `~/.cache/nunc-mens/models` |

Use absolute overrides outside the worktree. The index is `<state>/<repo-id>/index.sqlite3`. A clone, linked worktree, or moved worktree uses its own index. The model cache is shared across worktrees using the same cache root. Only the download command fetches model artifacts. A missing model leaves capture and keyword retrieval usable. After model setup, run `nunc reindex`, `nunc watch`, or `nunc serve` to prepare semantic retrieval.

## Watch registered sources

```sh
nunc init --source docs --source src
nunc watch
# Or watch one registered path or a path within a registered directory
nunc watch --source docs/decisions
```

The foreground process checks local inputs at startup and then every two seconds after each pass. It works with stdin redirected and reports status on stderr. Ctrl-C and SIGTERM request shutdown after the current pass. Journal recovery and source publication run as separate passes. Errors in one pass leave the other eligible to run. A repository with no registered sources runs journal recovery alone. Use `nunc reindex` to upgrade a keyword-only projection to semantic or reconcile a changed source registry after removing its last path.

The default watcher reconciles registered sources and the local journal. `--source` scopes changes and deletions to the selected repository-relative file or directory and leaves other rows as they were. It accepts a registered path that is temporarily absent, such as a directory removed by a branch switch. A scoped watcher can initialize a partial index. Search may report stale inputs elsewhere until a full-scope reindex or watcher catches up. `watch` retains the source registration.

Source edits between checks are coalesced. The current scheduler submits a small batch after two seconds without an observed change or after six seconds from the first observed change. Eight pending files or an estimated 128 KiB of affected file bodies submit a batch immediately. The deadlines govern submission after observation. Filesystem scans, an active publication and inference can add latency. Atomic saves, renames, deletions, and branch switches are discovered through the manifest and current Git state. An unsuccessful publication leaves the edits pending. Use `nunc sync` for immediate scoped publication before a subsequent search.

## Publish registered sources

```sh
nunc sync --source-file docs/decisions/storage.md
nunc sync --source-dir docs/decisions --json
nunc sync --from-git-commit HEAD~1
```

Choose one selection mode. Repeat `--source-file` for several exact paths. File and directory selections are repository-relative and must lie within a registered source. Missing paths are accepted so a sync can reconcile indexed deletions. A directory selection includes its descendants. Indexed revisions outside the selection are preserved, including journal entries and unrelated pending source edits.

The Git form compares the named commit to the current working tree, including staged and unstaged tracked changes, and publishes the current files. Renames contribute both the old and new paths. Untracked files are eligible through the explicit file or directory selections. The Git form skips paths outside registered sources and returns an empty report when none qualify. [Git diff reference](https://git-scm.com/docs/git-diff)

The command returns after the selected revision has been published, or reports an error if repeated concurrent changes prevent publication. Use `--json` for a report with `documents` (affected chunks), `embedded`, `reused`, and `deleted` counts. A no-change selection reports zero affected chunks. The command keeps registered source configuration intact. Use `nunc reindex` first if an older index lacks an input manifest or has pending semantic embeddings. Scoped publication can also initialize a partial index from a fresh repository.

### Git source hooks

```sh
nunc git source-hook install --event post-commit
nunc git source-hook status
nunc sync --queued-git --json
nunc git source-hook uninstall --event post-commit
```

Default `serve` and `watch` drain the worktree-local queue. Use `sync --queued-git` when running without a watcher. Hooks return after durably queueing Git revisions. The watcher combines pending requests and publishes them through the same scoped source sync used by the manual CLI. If inference or publication fails, the request remains pending. If a separate state directory is used for serving, select that directory for manual publication too.

Without `--event`, hook management selects post-commit, post-merge, post-checkout and post-rewrite. Repeat `--event` to manage a subset. The installer honors worktree-local `core.hooksPath` and preserves existing hooks, including nunc's Git memory capture hook. To combine with an existing hook, invoke `nunc git enqueue-source-sync post-commit` before the hook exits. For other hooks pass the event name and the original arguments through to the command. Forward the original stdin mapping to post-rewrite, or preserve a copy if another chained command also consumes it.

| Hook | Paths selected |
| --- | --- |
| post-commit | Compare the new commit to its first parent. For a root commit, include paths in the new tree. |
| post-merge | Compare `ORIG_HEAD` to `HEAD`. A squash merge or missing prior revision requests all registered sources. |
| post-checkout | Compare the old and new trees for a branch checkout. A path checkout, unchanged head, or missing destination requests all registered sources. An initial checkout with no previous commit uses the destination tree. |
| post-rewrite | Combine tree differences from Git's old/new mappings during amend and rebase. |

Rename comparisons include both paths. Publication reads the current worktree versions of selected files and reconciles deletions. Exact Git selections cover tracked tree differences, while an all-registered request can also discover eligible untracked files. Use the normal watcher or explicit sync for independent edits. If a queued revision disappears or the request exceeds the selection bound, nunc falls back to reconciling registered sources.

## Recover journal changes

```sh
nunc sync --journal --json
nunc watch --journal
```

`sync --journal` reconciles pending journal entries, edits, and removed files once. `watch --journal` runs the same reconciliation in the foreground and retries failures. Both use the last published revisions of registered sources. Searches can still report those sources as stale. Journal recovery retains the existing projection mode. Without an existing index, it initializes a journal-only projection and uses keyword mode when the model is unavailable. An existing semantic projection needs the model to embed changed notes. Use full-scope reindex to repair an incompatible manifest or to switch a keyword projection to semantic.

## Reindex progress

`nunc reindex` shows progress when stderr is a terminal. It reports discovery, reading, chunking, embedding and SQLite finalization. It shows phase counts when the total is known and elapsed time during long operations. The final display distinguishes new embeddings, reused vectors, unchanged chunks from a no-op refresh, and vectors skipped in a keyword-only pass.

Use `--no-progress` to suppress terminal output. Redirecting stderr or setting `CI` also suppresses the display. The existing stdout completion line stays available to scripts. In interactive mode, Ctrl-C cancels at the next indexing checkpoint and clears the progress line. In-flight model or filesystem operations may finish before that checkpoint.

## Search output

Default limit is 5, with a range of 1–1000. `--type` selects memories or sources. An empty result set is successful.

### Opt-in retrieval feedback

```sh
nunc search "SQLite writer coordination" --mode hybrid --json \
  --record-feedback --feedback-case case-01 --feedback-category concurrency
nunc feedback label --query-id "$query_id" --relevant "$chunk_id"
nunc feedback label --query-id "$query_id" --not-relevant "$other_chunk_id"
nunc feedback export > feedback.json
python3 -m benchmarks.retrieval.feedback feedback.json
nunc feedback clear --yes
```

Recording is off by default. An opted-in ranked search emits `Feedback query ID UUID` on stderr and keeps its regular stdout format. The same mechanism applies through a current server. Use the JSON result's `matched_chunk.id`, or a parent ID that appeared only once in the run. A new judgment replaces the previous judgment for that run and result. Unknown results, forgotten memories and changed bodies cannot receive new judgments. Earlier observations remain in the dataset until cleared.

The local dataset excludes query text, snippets, paths, metadata values and filter values. It retains IDs, content fingerprints, ranks, scores, timing, index and model identity, and coarse query parameters. Case and category labels are optional user-supplied slugs. Use non-sensitive labels and review exports before sharing them. Identifiers and content fingerprints may allow correlation with other data. The store resides in the private repository state directory under `feedback/`. Index rebuilds leave it intact. The 8 MiB cap requires exporting or clearing when full. Clear removes the live dataset, while exported copies and backups follow their own retention.

Judgments support offline analysis only. They leave ranking and durable notes under their existing rules. Missing labels reflect unknown relevance. Run the offline report from a source checkout. [Evaluation method](../benchmarks/retrieval/README.md#opt-in-feedback)

### Filter by entry metadata

```sh
nunc write --meta author=codex --meta project=backend --meta type=decision "Use SQLite WAL for concurrent reads"
nunc write --meta author=claude --meta project=backend "Investigate writer lock waits"
nunc search "SQLite concurrency" --filter project=backend --filter author=codex --json
nunc search --mode keyword WAL --filter project=backend --ids
```

Repeat `--meta` to set flat string fields in the entry's YAML front matter. Keys start with an ASCII letter or underscore and may then contain ASCII letters, digits, underscores, periods, and hyphens. Existing system fields and `created_at` are reserved. Each key may appear once. Only the first equals sign separates the key and value. Empty values are permitted and whitespace is retained. Metadata declares user-supplied provenance. An `author` or `reviewed_by` field carries no verified identity or approval.

Filters are case-sensitive exact matches and all supplied fields must match. A missing field fails even for an empty requested value. Semantic, keyword, hybrid and example search apply the filter before ranking. Other search constraints still apply. JSON results include a `metadata` object when the entry has fields. Date-only search filters the durable events directly. Temporal neighbors keep their own selection rules. Use `nunc reindex` to prepare an older index or `nunc reindex --keyword-only` if using keyword mode without the model.

Metadata-bearing writes save directly even while the FIFO server is running. Editing metadata in Markdown leaves the body and embeddings unchanged. Reindex or the full-scope watcher updates the indexed fields. Quote YAML strings that would otherwise parse as numbers, booleans, or null. Invalid, duplicate, or non-string custom fields stop reconciliation with an entry-specific error. Correct the header and retry.

The CLI reads existing JSON front matter. Upgrade older clients before sharing entries that use the new block YAML format. Raw FIFO producers can send optional metadata with a [session-specific separator](REPO_FIFO.md#optional-metadata).

### Persistent search

```sh
nunc serve --search-socket
# From another terminal in the same worktree:
nunc search --server 'SQLite writer lock' --mode hybrid --json
```

The existing foreground server publishes `.nunc/search-runtime/search.sock` when explicitly requested. Use `search --server` for that checkout's endpoint. The request uses the server's index and model-cache settings. Standalone search remains the default. When an explicit server request fails to connect, nunc reports the endpoint and startup command. Invoke search without `--server` to use a standalone process. Keyword search and search by example retain their usual model requirements.

The client and server share search options and rendering for text, JSON, Markdown, IDs, and timelines. The socket keeps at most eight waiting clients and one active search. Busy requests return a retryable error. The client allows up to 60 seconds for admission and results. Request input and response output each have a two-second I/O deadline. Use `--limit` or `--max-tokens` when a result exceeds the 8 MiB socket response limit.

The server can reuse a semantic query vector when the exact query text repeats in the same model session. Ranking, source selection and visibility are evaluated for every request. The cache stays in process memory and is discarded on model reload or server exit.

Ranked searches accept `--freshness off|hits|full`. By default, resident search uses `off` and reads the last committed projection without scanning the journal or registered source tree for changes. Standalone search defaults to `full`, which checks the durable inputs and warns when results may be stale. Set `freshness` under `[search]` in `.nunc/config.toml` to override both defaults. An explicit command-line option takes precedence. The resident process reads the current repository configuration for each search.

All policies apply current archive and forget rules. With `off`, explanations report `pipeline.index_freshness = "unchecked"`. With `full`, the result still comes from the published projection and a warning can accompany it. Run `nunc sync --source-file <path>` or `nunc reindex` to publish changes before searching.

`--freshness hits` checks filesystem metadata once per distinct returned source path after ranking and context budgeting. JSON reports a `source_freshness` object keyed by each checked path. It contains `status`, plus `indexed_mtime`, `current_mtime` and `indexed_at` where available. Non-JSON formats report the same information on stderr. `indexed_at` records when the current content revision entered the index. The comparison uses the source metadata recorded at publication, including modification time, change time, size and file identity.

The statuses are `unchanged_metadata`, `possibly_stale`, `missing`, and `unavailable`. Touching a file can produce `possibly_stale`. Matching metadata cannot prove identical contents. Legacy indexes may report `unavailable` until a reindex records the metadata. Symlinks and inaccessible paths report `unavailable`. The scope is limited to returned files. A check reflects one observation and may race with later changes. Automatic pre-search reconciliation as a separate strict policy remains optional future work. Use explicit `sync` to publish changes before a ranked query.

Closing the connection cancels queued work and stops active work at search checkpoints. An ONNX operation, SQLite operation, or snapshot read in progress may finish before the next checkpoint. The endpoint shares the [read-after-write contract](#read-after-write-across-processes). Use a successful reindex when a caller needs the next query to consider a durable write.

### Explicit publication

```sh
nunc serve --search-socket --no-watcher
# In the same worktree, after editing a registered source:
nunc sync --source-file docs/decisions/storage.md
nunc search --server --json --explain 'SQLite writer lock'
```

`--no-watcher` disables the server's background reconciliation of registered sources and journal edits. The FIFO and socket remain available. FIFO and direct capture can still publish new notes inline, and archive and forget still take effect through the live ledger.

`sync` publishes selected paths, including deletions, through the same cross-process locks and SQLite transaction as the watcher. Select both old and new paths for a rename or sync their containing registered directory. To publish all sources and the journal together, use `nunc reindex`. Use `sync --journal` to recover pending journal changes independently. After a successful publication, a new socket request on the same state directory sees the committed revision. An interrupted or failed transaction leaves the previous projection available. A concurrent reader sees one complete revision.

Ranked JSON explanations include `pipeline.index_revision`, the content fingerprint of the projection that supplied the hits. It can repeat after no-change reindexes or when an earlier snapshot is restored. Check `pipeline.index_freshness` separately. The fingerprint alone cannot show whether the filesystem changed since publication.

### Keyword search

```sh
nunc reindex --keyword-only --source docs
nunc search --mode keyword SQLITE_BUSY --explain --json
nunc search --mode keyword -- --summary-stdin
```

Semantic search remains the default. Keyword search uses SQLite FTS5 and needs a text query. Run either kind of reindex once to prepare keyword search for an older database. `--keyword-only` uses existing compatible layouts and vectors when available. For new or edited documents it uses structural chunking with an approximate UTF-8 byte budget and can leave semantic indexing pending. A regular reindex restores the configured model-based layout and fills missing vectors. Chunk IDs are preserved wherever the actual chunk text stays identical.

Keyword queries treat input as literal text. Multiword queries match any indexed term. A single path-like or flag-like argument searches the sequence of its terms and promotes literal matches when present. A single indexed relative path, memory UUID, or Git SHA (including prefixes of at least seven hex digits) can match provenance directly. A path with multiple components can also match the end of an indexed source path when there is no full path match. Exact matches score one point plus the normalized BM25 contribution. The contribution is `-bm25 / (1 - bm25)` for SQLite's negative BM25 and zero without a lexical match. Recency contributes separately when requested. Keyword explanations report `exact_match`, `bm25` when scored by FTS5, and the final score.

### Hybrid search

```sh
nunc reindex
nunc search --mode hybrid 'SQLite writer lock' --explain --json
```

Hybrid uses a text query, the cached embedding model, and a regular reindex to prepare both branches. Each independently retains up to `max(100, 2 × limit)` filtered chunks, in score order with chunk ID as the tiebreaker. Reciprocal rank fusion uses `k = 60`. Each present branch contributes `61 / (2 × (60 + rank))`, so two first-place ranks produce 1. The optional recency contribution is one quarter of the configured semantic contribution, capped at 0.05. It applies after fusion. `--sort recent` orders the fused shortlist by original time, and relevance or recency ties use the chunk ID. Parent deduplication when requested and output budgets apply after fusion, so repeated chunks can crowd a shortlist. Normal and raw visibility work across both branches.

`--explain --json` exposes branch ranks and contributions under `fusion`, cosine and native BM25 when available, and the final score. A chunk can qualify through one branch. Branch evidence appears only when the chunk ranked in that branch, and a keyword provenance hit can lack BM25. Semantic search by example remains available through `--similar-to`.

### Ranked IDs for shell pipelines

```sh
nunc search "SQLite locks" --ids --type memory
nunc search "SQLite locks" --ids --type memory | xargs -r nunc archive --dry-run
```

`--ids` emits one parent ID per line in rank order, with each parent's best-ranked eligible chunk determining its position. The limit counts unique parents. Captured and Git-derived memories both use UUIDs. Project sources use stable `source:<hash>` parent IDs. Use `--type memory` when passing IDs to a command that accepts only memory UUIDs. Existing source, sort, recency, and visibility rules apply. `--json` and `--explain` conflict with `--ids`. Empty searches succeed with empty stdout. Errors and index-freshness warnings go to stderr.

### Search selected project documents

Register a documentation folder with `nunc init --source docs` or `nunc reindex --source docs`. Organize architecture decisions, specifications, RFCs, plans, incidents and research as ordinary files under that folder.

```sh
nunc search "SQLite concurrency" --source docs/decisions/ --source docs/design/
nunc search "SQLite concurrency" --source docs/incidents/ --source-file docs/rfcs/sqlite.md
nunc search "SQLite concurrency" --source .nunc/entries/
```

Paths are relative to the worktree root, even from a subdirectory. A directory passed to `--source` matches recursively by path components. An existing file passed to `--source` or `--source-file` matches exactly. Repeated directory and file filters form a union applied before ranking and limiting. Use `--source .nunc/entries/` to include memories alongside selected project documents. `--type memory` still works on its own.

Choose paths inside a registered source. Absolute paths, parent traversal, symlinks, special files and directories passed to `--source-file` are rejected. An existing empty directory yields no results. A deleted path remains usable while matching rows exist in the stale index. With `--freshness full`, the search also reports a freshness warning. Once reindex removes those rows, that missing path produces an error.

- `--context chunk` returns the matched slice and is the default. `section` returns its enclosing Markdown section up to the next heading. `parent` returns the original full note body or source file. For plain text, section context is the full file. These options change the returned text while ranking the same chunks.
- `--sort semantic` orders by the selected mode's final relevance score. `--sort recent` uses the original timestamp first, then score, with undated sources last. Exact ties use the stable chunk ID.
- `--recency-boost` enables a maximum contribution of 0.05. Specify `--recency-boost=0.1` for a different maximum, with 0 disabling it and 0.2 as the limit. The contribution is `maximum × 2^(-age_days / half_life_days)`, with a default half-life of 90 days. Future timestamps are treated as age zero. Missing timestamps contribute zero. The final score is cosine plus the contribution and can exceed 1.
- `--explain` exposes the matched text, provenance, chunk strategy, context, sort, recency contribution and final score. Semantic evidence includes cosine and the model ID, revision and dimensions. The CLI takes one reference time per search.
- `--raw` includes archived and undone memories. Forgotten entries are excluded in every context.

`--json` returns `mode_used`, `repo_id`, `warnings` and `results`. The original hit fields are retained. `matched_chunk` adds its ID, parent ID, chunk and parent SHA-256, heading hierarchy, one-based inclusive lines and zero-based half-open byte range. Memory locations are relative to the body after front matter. Memory rows keep their parent UUID as `id`. Git results include original commit provenance under `git` and `entry_kind: "git-commit"`. Memory rows expose status, optional archive target and originating source IDs. With `--freshness full`, search reports stale or unverifiable snapshots in `warnings`.

### Diagnose retrieval

```sh
nunc search "SQLite lock" --source docs/design --explain
nunc search "SQLite lock" --since 7d --limit 10 --max-tokens 1000 --explain --json
```

With `--explain`, console and Markdown pipeline diagnostics go to stderr. JSON adds a `pipeline` object with the retrieval mode, stage availability, index freshness and exact counts from the current scan. Counts start with indexed chunks in the selected type scope. The source filter runs first, followed by reference exclusion, ledger visibility and time filtering. After scoring, the report identifies the ranking unit, the count removed by parent deduplication, the count beyond the top-K limit, and budget omissions. Stage exclusions count chunks. Limit and budget counts use the named ranking unit.

Compare the type-scope and source-filter counts to diagnose path scope. In keyword mode, the type-scope count starts at FTS5 and literal provenance matches in that type. In hybrid mode, the top-level filter counts describe the semantic scan, `fusion_counts` describes keyword scope and both shortlists, and `scored_chunks` counts distinct fused chunks. Compare the scored, ranked, and returned counts to distinguish limits from budget omissions. A stale index can omit durable entries that the scan never saw. Use `nunc doctor --deep` or `nunc reindex` to check freshness. Diagnostics report aggregate counts for examined rows and keep forgotten text and IDs private.

### Context budget

```sh
nunc search "FIFO concurrency" --context parent --max-tokens 2000 --json
```

Use a positive `--max-tokens` with chunk, section, or parent context. Search considers the highest-scoring chunk per parent, up to `--limit`. It reserves a matched excerpt for ranked parents before expanding nearby context with the remaining budget. A result that cannot fit can leave a gap in the original ranks. Type and source filters, archive visibility, and `--sort` still apply. `--ids` conflicts with `--max-tokens`.

JSON and ordinary console output use the sum of `ceil((UTF-8 bytes in the compact JSON result + 1) / 4)` for each returned result. This includes text, provenance, window fields, and any explanation. The extra byte allows for a result separator. It excludes the response envelope, warnings, and console presentation. The estimate will differ from the count reported by an LLM tokenizer.

A budgeted JSON response adds a `budget` object with `max_tokens`, `estimated_tokens`, `truncated_results`, `omitted_candidates`, and the estimate identifier. The omitted count refers to candidates considered after ranking and the unique-parent limit. Each result adds a `context_window` with the returned text's original byte and line ranges and a `truncated` flag. `matched_chunk` continues to describe the original match. With `--explain`, the matched text is the intersection of the original chunk and returned window. Text mode labels shortened results and reports aggregate budget usage on stderr.

Markdown windows use complete top-level blocks and may extend a partial chunk to include its enclosing block. The budget still applies. A Markdown block that cannot fit is skipped whole, including oversized fenced code or very long paragraphs. Other sources use complete lines. When provenance and a matched excerpt cannot fit for any candidate, search succeeds with empty results and reports the omission count.

### Search by example

```sh
nunc search --similar-to "$memory_id" --ids
nunc search --similar-to docs/design/sqlite.md --source docs/decisions --max-tokens 2000 --json
```

Supply a memory UUID or a file path relative to the repository root. The reference must have current indexed embeddings. File references follow the registered-source and ignore rules. Use `--raw` to use an archived reference or include archived candidates. Forgotten references are unavailable. A changed or unindexed reference requests a reindex.

Search uses the mean of up to 64 distinct unit-normalized passage vectors from the reference, selected in content-hash order. It uses only stored vectors, so a compatible index is sufficient with the model cache absent. The strongest matching chunk represents each eligible target parent. All chunks belonging to the reference are excluded. Filters and limits select the other documents, and the usual context, budget and formatting options apply. JSON adds a `reference` object with the ID, path, kind and passage count.

Use this command to explore related records. Use `nunc duplicates` when you need duplicate-specific evidence or a cleanup preview.

### Markdown context bundle

```sh
nunc search "SQLite concurrency" --format markdown --context section --max-tokens 2000 > context.md
```

The bundle uses one section per ranked parent and accepts the same context, visibility, and source filters as ordinary search. A section gives the path, parent and matched chunk IDs, matched lines, heading path, and available timestamp or Git origin. Retrieved text is a literal fenced excerpt. Its outer fence is sized to preserve any fences and headings from the original. Budgeted sections include returned line ranges and label shortened context.

This format estimates usage as the sum of `ceil(UTF-8 bytes in the rendered section / 4)`. It charges every byte on stdout, including result headings, metadata, delimiters, separators, and requested explanation. Budget totals and warnings go to stderr. If no result fits, stdout is empty. `--format markdown` conflicts with `--json` and `--ids`.

## Calendar search and timeline

```sh
nunc search --yesterday --json
nunc timeline --since 7d --group-by day
nunc timeline --from 2026-11-01 --to 2026-11-15 --entry-kind git-commit --ids
nunc search "SQLite concurrency" --since 7d
```

Only events with an original timestamp match a time filter. Journal events use their recorded timestamps, and Git events use the original committer time. Source documents are currently undated.

`--yesterday` and dates use the local timezone. Calendar ranges include both date endpoints, and daylight-saving days include all instants with the given local date. An RFC 3339 start instant is inclusive and an RFC 3339 end instant is exclusive. `--since 7d` is an elapsed duration ending at the time the command starts. Durations use positive integers with `s`, `m`, `h`, `d`, or `w`.

Date-only search and ordinary timelines read the journal and ledger directly. Their JSON has `mode_used: "temporal"` and a `results` array containing IDs, original timestamps, local days, kind, paths, titles, excerpts, visibility, and Git provenance when available. The latest records up to `--limit` are shown oldest first, with ties ordered by ID. `--group-by day` adds a date-to-ID map in JSON and headings in text. `--entry-kind` selects `memory`, `git-commit`, or `consolidation`. A Git entry and a manual note remain separately attributed records even when they describe the same work.

```sh
nunc search "SQLite locking" --related-by time --window 2h --json
nunc timeline --around "$memory_id" --window 2h --json
```

The first command ranks semantic anchors, then reports nearby records separately under `temporal_context`. The second uses one known ID and works without embeddings. The default window is two hours in either direction, inclusive. A search date filter applies to anchors, so neighbors can cross that filter boundary. A timeline date filter or entry-kind filter applies to the neighbor list. An activity appears once even when it overlaps several anchors, and each relation records the anchor ID and signed millisecond delta. Neighbors are limited separately and ordered by closest absolute delta, then event time and ID. Every anchor is excluded from those results. Time proximity describes when records occurred and carries no claim about what connects them.

Default results hide archived and undone entries. `--raw` includes those records, and forgotten entries remain omitted. `timeline --ids` prints the displayed IDs only. A query with `--related-by time` supports text or JSON output. Context budgets and Markdown bundles apply to ordinary semantic retrieval.

### Dynamic topics

```sh
nunc timeline --yesterday --group-by topic
nunc topics --since 7d --json
nunc topics --around "$memory_id" --window 4h --threshold 0.88 --json
```

Both topic views group the same set of time-filtered events. An anchor window selects its nearest eligible records and excludes the anchor itself. The limit bounds the number of events considered before grouping. Topic labels come from the most representative member's recorded title or commit subject. Each topic reports the minimum pairwise cosine and complete member provenance. Labels and groups are heuristic views computed for each invocation.

The topic view averages normalized, distinct indexed passages for each current parent. It considers events chronologically. Every pair in a group must meet `--threshold`, which defaults to 0.90. Entries that fit multiple groups, have weak matches, or lack current vectors stay visible under `ungrouped` with a reason. Existing compatible vectors work without a model cache. A missing index leaves events ungrouped and reports the condition. `--ids` prints each selected event ID once in timeline order, or nearest-first around an anchor, and bypasses clustering. Around output includes the anchor and its temporal radius independently of the semantic groups.

### Search configuration

```toml
sources = ["docs", "src"]

[chunking]
strategy = "structural" # or "semantic"
tokens = 384             # 32–480; leaves room for model framing
semantic_threshold = 0.80

[search]
recency_boost = 0.0
half_life_days = 90.0

[git]
message_bytes = 16384
max_paths = 64
diff_context_bytes = 0
```

Both strategies preserve CommonMark heading paths and group blocks within a section. Semantic splitting checks cosine between adjacent blocks and adds a boundary below the configured threshold. Use `nunc reindex` after changing chunk settings.

### Duplicate discovery

`nunc duplicates [ID] --json` groups exact matches by whitespace-normalized, case-sensitive SHA-256. Each group includes its stable ID, a reference entry, individual members and evidence, and suggested cleanup IDs. The reference is the oldest timestamped member by absolute time, with the ID breaking ties and untimestamped sources sorted last. The original `matches` array remains available for pairwise consumers. Passing an ID selects its exact group and restricts semantic pairs to that parent. An explicit ID serves as the semantic reference for those pairs.

Run `nunc duplicates --interactive` to review full memory and source bodies on terminal stdin and stderr. The session shows the recommended keep entry, candidate IDs, paths, timestamps and match evidence. Use `--exact` for model-free review or `--raw` to include archived entries. Long bodies are paged and terminal control characters are shown as escaped text.

At the action prompt, Enter skips the group, `k` keeps its entries, and `q` exits. Use `forget NUMBER` to select one memory, including the recommended keep entry if appropriate. Source files are read-only. The command shows the same dependency warnings as `nunc forget --dry-run` and requires the exact phrase `forget UUID` on a complete line. Enter, EOF, or Ctrl-C before confirmation leaves the entries intact. The command rechecks the reviewed entries and dependency plan before committing, then reloads groups after a deletion. Surviving summaries remain untouched. Interactive review conflicts with `--json` and `--forget-ids`.

With the default 0.90 threshold, indexed passage comparisons can find paraphrases and similar passages. Each semantic member has direct evidence against its reference, with both matched chunk locations where applicable. A parent can appear in more than one group because two matches through a shared parent do not establish a third match. High similarity can flag conflicting revisions. Semantic matches are for review. `--limit` caps both group count and the retained pair list. `--exact` works without an index or model. Default discovery omits archived and undone entries. `--raw` includes them for review. Forgotten entries are always omitted.

```sh
nunc duplicates --exact --forget-ids | xargs -r nunc forget --dry-run
```

Cleanup candidates require an active ordinary journal entry with a body byte-identical to the active ordinary reference. References, source files, Git records, archived entries, and entries referenced by a consolidation are excluded from suggestions. The IDs output requires `--exact` and emits only UUIDs, one per line, with no output when none qualify. Read the preview before issuing an explicit forget. Even byte-identical bodies can have different capture metadata, and forgetting still uses its own dependency checks and confirmation.

`nunc write --check-duplicates [--threshold N]` reports candidates on stderr before normal capture. Capture continues if the model or index is unavailable. Neither duplicate command suppresses entries. Semantic all-pairs comparisons scale quadratically with indexed chunks.

### Short memory review

```sh
nunc short
nunc short --max-tokens 100 --json
nunc short --ids | xargs -r nunc forget --dry-run
nunc search --similar-to "$memory_id"
nunc consolidate candidates "related subject" --json
```

`short` reads whole durable memory bodies. Registered source files, archived memories, and forgotten memories are excluded. The inclusive threshold defaults to 50. Zero is valid and returns no hits because the entry format requires nonblank text. The estimate counts the same UTF-8 groups of up to four bytes used by offline structural indexing. Heading markers, list markers, code fences, and whitespace in the body count. Front matter is excluded. Review uses the same count with or without a model cache.

Rows are ordered by estimated token count, then UUID. JSON returns an array with `id`, `tokens`, `preview`, and repository-relative `path`. Text and JSON previews fold whitespace and display up to 100 characters plus a truncation marker. `--ids` emits one UUID per line and conflicts with `--json`. Use the full Markdown to decide whether to retain, consolidate, or explicitly forget a memory.

## Git history

```sh
nunc git ingest HEAD
nunc git import --all --dry-run
nunc git import --limit 100 --since 2026-01-01
nunc git import --range HEAD~50..HEAD
nunc git sync
nunc git hook install
nunc git hook status
nunc git hook uninstall
```

Default import and sync walk current HEAD ancestry in Git's descendants-first topological order. `--all` considers commits reachable from all refs. `--range A..B` takes commits reachable from B and excludes those reachable from A. Range and all are mutually exclusive. Date (UTC midnight, Git committer date) and positive limit can narrow any scope. Merges produce their own memory and use first-parent changes. Sync walks HEAD but opens commit details only for unseen IDs. Rewritten commits with new hashes are new memories. Existing Markdown from earlier commits remains available. Interrupted imports can be rerun and dry runs create no durable files.

The optional managed post-commit hook invokes the installed CLI path and leaves Git commit success independent of ingestion. An existing or shared hook is preserved, with instructions to chain `nunc git ingest HEAD` explicitly. The command honors worktree-local `core.hooksPath`. Entries include full SHA, author, both dates, bounded messages and filtered changed paths/statistics. Binary bodies and patch hunks are omitted by default. Enabling `git.diff_context_bytes` adds bounded, heuristically redacted text for included paths. Inspect imported content before sharing it. Capture works without a model or server. Cached inference reconciles after runs selecting up to 256 commits. For larger runs, use the watcher or run `nunc reindex` after capture.

## Reversible archive

```sh
nunc archive "$first" "$second" --dry-run --json
nunc archive "$first" "$second"
nunc search --raw "FIFO concurrency"
nunc unarchive "$first"
```

Archive and unarchive validate all specified IDs before publishing one atomic ledger update. Repeating an operation reports unchanged IDs. Dry runs leave Markdown, the ledger, and SQLite unchanged. Changes take effect for subsequent retrieval without inference or reindex. Raw search labels manually archived memories with `archive_reason: "manual"`. A forgotten memory cannot be restored.

An entry hidden by consolidation remains owned by that operation. Use `nunc consolidate undo` to restore its originals. A manual archive of an active summary hides the summary while preserving its existing sources and associations. Undo leaves the summary raw-only with status `undone`.

## Compare memories

```sh
nunc diff "$old_id" "$new_id"
```

Pass two journal UUIDs. The command reads the original Markdown bodies, including archived memories, and omits generated metadata. A change prints a unified diff with stable UUID headers, three lines of context, and plain text suitable for a pipe or patch file. Extremely large changed regions may be represented as a single replacement hunk. Identical bodies produce empty stdout and exit 0. Differences exit 1. Invalid, missing, forgotten, corrupt or empty entry files and operational failures exit 2 with diagnostics on stderr. The operation leaves the entries, ledger and index unchanged and works without a model.

## Consolidation and forget

```sh
nunc consolidate candidates "FIFO concurrency" --json
nunc consolidate apply --entries "$first,$second" --summary "An external summary."
nunc consolidate apply --entries "$first,$second" --summary-from-file summary.md
nunc consolidate apply --entries "$first,$second" --summary-stdin < summary.md
nunc consolidate undo "$summary"
nunc forget "$first" --dry-run --json
nunc forget "$first" "$second" --yes
```

The three summary inputs are alternatives for a single operation. Generate the summary text externally. Candidates return one best match per active parent with full body and revision. Pass repeating `--revision ID=HASH` preconditions using the candidate parent hash for stale-write protection. Applying an identical summary to unchanged entries can safely be retried. A nested summary must be undone from the outside inward. Undo restores surviving originals and leaves the old summary in `--raw` with status `undone`.

Forget validates every target, warns about direct and transitive dependent summaries, and requires typing `yes` in an interactive terminal or using `--yes`. Both modes show dependency warnings. A dry run writes nothing. Forget deletes only explicitly named UUIDs and retains no deleted body in its tombstone. Surviving summaries remain byte-for-byte unchanged and display forgotten-source markers. Git backfill respects tombstones. Forgetting a summary explicitly preserves its archive associations until that consolidation is undone. Git history, backups, filesystem remnants, and text copied into surviving summaries may still retain the information.

## Receipts and exit status

`Saved <id> <path>` means the Markdown file was durably published. `Queued for FIFO delivery` confirms the client wrote its frame to the FIFO. Use `log` when the caller requires a durable receipt.

Exit status is 0 on success, 2 for CLI syntax or argument parsing errors, and 1 for invalid input detected after parsing or operational failures. `diff` uses its own comparison exit statuses described above. Model, database, and filesystem errors go to stderr.

## Diagnose and repair the search index

```sh
nunc doctor --deep
nunc doctor --deep --json
nunc repair --dry-run --json
nunc repair
```

Deep diagnostics and repair dry runs open the index read-only and do not download the model. They compare the durable snapshot with indexed parents, chunk identities and hashes, path and line provenance, and embedding shape and validity. The audit also checks ledger lineage and reports leftover files from interrupted forget operations. JSON includes stable finding codes, severities, counts, sample identifiers, and the proposed action. Findings are a report and can be present when the command exits successfully.

Repair rebuilds the disposable SQLite index atomically when the cached model is available. When inference is unavailable, it can remove demonstrably stale, orphaned, invalid, or forgotten rows from a compatible index. Run `nunc models download` if needed, then retry repair to restore missing vectors. A malformed ledger or a missing consolidation target requires manual restoration or correction. The index uses rollback journaling. Unexpected WAL or shared-memory files require inspection before repair will replace the index. Repair does not edit or delete memory Markdown, including files left by interrupted forget. Retry the explicit forget operation to finish its durable file cleanup.

The audit detects wrong model metadata, mismatches between indexed text and its durable source, and invalid vector sizes or values. A finite vector with the correct size and matching provenance cannot be authenticated by this audit. Keyword-only snapshots may report `EMBEDDINGS_PENDING` until a regular reindex.

## Read-after-write across processes

Use `nunc log` or a `nunc write` that reports `Saved` when a caller needs a durable Markdown receipt. The receipt includes the new entry UUID. On an initialized semantic projection, a successful inline publication makes that entry eligible for the next search. If indexing is pending, recover the journal with `nunc sync --journal` or let the watcher catch up. Use `nunc reindex` when first preparing a semantic projection. Normal ranking, filters, archive state, and the result limit still govern the results.

A FIFO receipt reports that the client wrote its frame. Wait until the server publishes the Markdown or confirms the saved entry before reindexing for read-after-write visibility. After a stopped server, direct capture still works via `nunc log` or the direct fallback in `nunc write`.

Independent processes in one worktree share Markdown, the ledger, and the index. Search and rebuild coordinate with local advisory locks. A search already in progress may observe the prior state. A new search after a completed archive or forget observes the ledger update, including when older rows remain in SQLite. Worktrees and separate clones have separate local journals and index paths. Intentional Git distribution can share tracked entries and configuration, and each checkout builds its own index.
