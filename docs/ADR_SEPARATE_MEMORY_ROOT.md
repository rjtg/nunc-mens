# Separate working projects and memory checkouts

Proposed for review under [#43](https://github.com/rjtg/nunc-mens/issues/43). The command syntax in this document describes the proposed interface.

## Why separate the roots

`Repo` currently serves as the storage identity, the Git command directory, and the boundary for registered sources. `NUNC_REPO_ROOT` replaces that identity for every command. The memory lock, ledger, FIFO ownership lock, and search socket belong to the selected root. The SQLite state key is derived from its canonical checkout path. Those storage boundaries can stay intact when the working project is separate.

A trial ran the current executable from one Git repository with `NUNC_REPO_ROOT` set to another. Capture wrote three entries in the second repository and left the first repository without a `.nunc` directory. Of two deliberately tagged notes, an explicit keyword metadata filter returned one and an unfiltered search returned both. `git ingest HEAD` captured the second repository's commit. This establishes the compatibility behavior and the project-routing gap.

## Root and project selection

Use an explicit local environment binding in the first implementation. This keeps a checkout's tracked configuration from redirecting an agent's writes.

| Mode | Selection |
| --- | --- |
| Existing behavior | With no split-root variables, `NUNC_REPO_ROOT` retains its current meaning. Otherwise discover the Git worktree from the invocation directory, or use that directory in standalone mode. |
| Split-root behavior | With `NUNC_MEMORY_ROOT` and `NUNC_PROJECT_ID`, discover the working project from the invocation directory. Use the separate memory root for all durable and indexed state. |
| Ambiguous or invalid configuration | Fail before opening an index, connecting to a server, or saving a note. Both split variables are required together and cannot coexist with `NUNC_REPO_ROOT`. |

`NUNC_MEMORY_ROOT` is an absolute path to the root of an existing Git worktree. Canonicalize it and refuse a missing checkout, nested directory, non-worktree path, or a checkout identical to the working project. The working project can be a standalone directory, with Git operations requiring a Git worktree. The project ID is an explicit, case-sensitive string matching `[A-Za-z0-9][A-Za-z0-9_.-]{0,127}`. Use the same ID on other machines for equivalent project checkouts and different IDs for unrelated projects. Basenames, paths, remotes, and provider names are unsuitable defaults for durable identity.

For example, once the interface is implemented, an agent launcher can set the binding once in a shell started inside the working project:

```sh
export NUNC_MEMORY_ROOT="$HOME/projects/agent-memory"
export NUNC_PROJECT_ID=my-app
nunc init
nunc write --meta author=codex "Use WAL mode for concurrent reads."
nunc search "concurrent SQLite readers" --json
```

Keep the binding in an agent launcher, shell profile, or other local setup, with the appropriate project ID for each agent. The first implementation can leave existing repository config, state path formulas, index layout, model cache, and Git ignores in place. A configured state or cache path must resolve outside both roots in split mode. No global registry or migration of existing notes is needed.

## Isolation and command scope

Split mode supplies a durable `project=<project-id>` metadata field on capture. A supplied field with the same value is allowed, and a conflicting field is rejected. Default retrieval intersects the active project with any additional filters before ranking. Missing or different project fields exclude a memory. An explicit `search --all-projects` opts into all memory projects and untagged memories, with normal archive and forget visibility. An explicit metadata filter can still narrow that selection. Use explicit store context to browse the memory repository's registered source files.

This is protection against accidental mixing by cooperating agents sharing a checkout. The owner's filesystem access still permits reading the entire store, sending raw FIFO records with arbitrary project labels, or running in explicit store context. Use separate checkouts and OS permissions for confidential isolation. Project and author fields are user-supplied.

| Command | Proposed split-root behavior |
| --- | --- |
| `init`, `reindex`, `watch` | Initialize or reconcile the memory checkout. Stored source registrations are relative to that checkout. |
| `log`, `write` | Save into the memory checkout with the active project ID. The direct receipt is preserved for these metadata-bearing writes. |
| `serve` | Host one owner-only FIFO and optional search socket per memory checkout. A single server serves multiple cooperating project clients. |
| `search` | Rank only memories in the active project unless `--all-projects` is set. Date-only search uses the same policy. A reference memory for `--similar-to` and neighbors from `--related-by` must be inside the chosen scope. A file reference requires explicit store context. `--raw` changes archive visibility only. |
| `timeline`, `topics`, `duplicates`, `short`, `diff` | Apply the project rule to entries, including explicit identifiers and related items. Duplicate suggestions must stay within the project. Until an adapter enforces that rule, return an error with instructions for explicit store context. |
| `archive`, `unarchive`, `forget`, `consolidate` | Resolve named entries in the active project under the same ledger lock used for the change. Check an entire batch before mutating it. Store new summaries with the project ID. Preview dependencies outside the project as a count and a warning, without exposing their content. Cross-project repair or lifecycle work requires explicit store context. |
| `status` | Show the working root, memory root, and project ID. |
| `doctor`, `repair` | Use the existing whole-store inspection and reconcile behavior in explicit store context. In split mode, direct callers there before displaying or mutating whole-store diagnoses. |
| `git ingest`, `git import`, `git sync` | With an explicit `--from-project` selection, read Git history from the working project and save it into the memory checkout with the project ID. Without that selection, return an actionable error. Key new split imports by the explicit project ID and full Git SHA for retry and clone stability. Keep legacy IDs in single-root mode. |
| `git hook` | Keep initial hook management in single-root mode. Reject installation or edits in split mode. Test existing managed hooks under the split environment so they cannot accidentally ingest either repository. |
| `models` | Keep the local cache and the explicit download workflow. |

An operator can explicitly select store context for a whole-store command without changing directories:

```sh
env -u NUNC_MEMORY_ROOT -u NUNC_PROJECT_ID NUNC_REPO_ROOT="$NUNC_MEMORY_ROOT" nunc doctor --deep
```

## Transport, storage, and Git distribution

- A CLI process selects the memory checkout before looking up a FIFO or socket. A raw producer addressing that FIFO supplies `project=<id>` using the existing metadata separator. Untagged raw captures remain ordinary store entries and are excluded from default project views. The server never guesses a raw writer's working directory from its own startup context.
- A project-scoped socket request carries the selected project or explicit all-projects intent. Enforce it in the server for both referenced entries and result candidates. Use a versioned request capability so a client can fail clearly on an older server rather than send a request that could be interpreted as unscoped. Retain compatibility for existing single-root socket requests and keep socket reuse separate from project metadata.
- One memory checkout has one ledger, one SQLite index, and one set of store locks. Keep the memory-lock-before-index-lock rule. Concurrent project writers use independent entry IDs and the same transaction path. A restart or index rebuild reconstructs project fields from the same Markdown. New import tombstones must cover the project-specific Git IDs as well as their commit hashes.
- Git distribution stays explicit. Track only intentionally shared Markdown and the associated ledger in the memory checkout. Keep FIFO, socket, locks, cache and index outside Git history. Inspect changes before committing, resolve ledger conflicts with the collaborating writer, and rebuild the derived index after syncing. `forget` affects the selected checkout and its index. Earlier Git objects, other clones, backups and surviving summaries may still retain information.
- Existing untagged memories keep their content and IDs. They are visible in explicit store context or all-project search, and they enter a default project view only when the operator deliberately adds its durable metadata. A renamed memory checkout uses the current path-based state identity and can rebuild from Markdown and the ledger.

## Alternatives and follow-ups

The existing override plus manual filters works for single commands and remains supported. It conflates working and storage roots, requires callers to remember every filter, and changes the target of Git operations. A tracked project setting would simplify discovery but could redirect I/O after a pull. An absolute-path or remote-derived project ID would require reconciliation across clones, remotes and standalones. Separate indexes or worktrees per project give stronger deployment boundaries and remain an option for users who prefer physical separation.

The first implementation keeps source indexing inside the memory repository. Cross-repository source discovery and watcher behavior, automatic hook routing, and a local configuration file for remembering bindings are separate follow-up proposals after the two-root contract is verified.

## Verification before closing #43

1. Use two independent Git repositories and nested invocation paths. Verify Markdown goes to the memory checkout and no project index or runtime directory appears. Repeat with two clients sharing the store and writing separate project IDs. A missing checkout, conflicting override, invalid ID and conflicting user metadata must fail before a write.
2. Verify default search, explicit all-project search, metadata filters, source options, date-only search, example references and temporal neighbors. Repeat with a shared server, a restarted server, an unsupported socket capability and an index rebuild.
3. Capture an explicitly attributed raw FIFO record. Verify ordinary capture and an older plain client still work. Test archive, forget and consolidation with mismatched IDs and ensure a rejected batch leaves the ledger and all entry bodies unchanged.
4. Give the two repositories distinct HEADs. Demonstrate that unqualified split Git commands fail and the qualified import captures only the project SHA. Verify repeat import, project-scoped tombstones, and the legacy override behavior.
5. Run formatting, Clippy, and the full suite. Exercise model-free keyword paths and the prepared local E5 model in disposable fixtures. Record executable commands, observed result IDs and provenance, and any limits in the dogfooding report.
