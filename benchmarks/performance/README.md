# Search performance fixtures

This fixture is for the standalone and resident scale experiments in [#29](https://github.com/rjtg/nunc-mens/issues/29). For labeled quality judgments and comparisons with QMD, see the [retrieval benchmark](../retrieval/README.md).

```sh
scratch=$(mktemp -d)
python3 -B benchmarks/performance/generate.py "$scratch/repo" 1000
(
  cd "$scratch/repo"
  NUNC_STATE_DIR="$scratch/state" nunc reindex --source docs
)
```

Generate 1,000, 10,000, 50,000, and 100,000 files in separate scratch repositories for a scaling run. Each source contains one short paragraph. The generator cycles through 256 distinct bodies with four distributed topics so embedding reuse keeps initial corpus construction practical. Report this as a search-scaling fixture with embedding reuse. `--unique-text` gives each document its own indexed body and is suitable for measuring indexing cost with much less reuse.

Every generated repository includes `queries.json` with conceptual prompts and exact ticket identifiers. Both query kinds have unfiltered, directory, and exact-file variants. At 1,000 chunks, the conceptual prompt “parallel writes” found a runbook in semantic and hybrid modes and had zero keyword matches. Exact identifiers exercise keyword scoring on the same fixture. The query file is outside the indexed `docs` tree.

## Standalone scale benchmark

Build with the optional profiling feature and point the runner to a cache prepared using `nunc models download`. Use a scratch location with room for four generated repositories and their SQLite indexes. Each repository and state directory is isolated.

```sh
cargo build --release --locked --features search-profile
scratch=$(mktemp -d target/nunc-scale.XXXXXX)
python3 -B -m benchmarks.performance.run --root "$scratch/fixtures" \
  --output "$scratch/scale.jsonl" --nunc target/release/nunc \
  --model-cache "$NUNC_MODEL_CACHE_DIR"
python3 -B -m benchmarks.performance.summarize "$scratch/scale.jsonl"
```

The runner defaults to all four sizes, all three modes, four topics, and two rounds. Use repeated `--size` or `--mode` flags for targeted runs. Use `--topics 1` for one concept and one exact identifier per filter and mode. Increase `--rounds` for more stable percentile estimates. The summarizer reports nearest-rank p95 and p99, so tails from small samples are observed maxima. Throughput is serial queries divided by summed request time.

Each request starts a new process. The first pass follows indexing. The repeated pass follows one recorded warm-up request per mode. The operating-system page cache stays in place throughout. The paired runner below measures a persistent ONNX session and verifies query cache behavior.

The profiling feature adds no CLI arguments. Setting `NUNC_SEARCH_PROFILE=1` emits one diagnostic JSON object tagged `nunc-profile` on stderr. Ordinary JSON and other stdout formats retain their existing contract. Scan spans include SQL retrieval, decoding or lexical scoring, and shortlist ranking. The source and visibility filter spans are measured inside them. `outside_cli` is the difference between process wall time and the post-argument-parse CLI span. It includes process startup, argument parsing and final shutdown. The remaining CLI time also includes cleanup between timed stages. The feature takes timestamps for each examined filter and adds some overhead. Default builds elide the timing spans.

Measurements include the machine, platform, model revision, index cost recorded separately from search, phase, mode, filter, latency, memory, and raw timings. The small-scale retrieval comparison is documented separately. [Retrieval comparison](../../docs/BENCHMARK_QMD.md)

The [recorded baseline](../../docs/BENCHMARK_SCALE.md) links to the raw 1,000–100,000 chunk measurements. Recreate all of its tables with `python3 -B -m benchmarks.performance.summarize benchmarks/performance/results/standalone-linux-x86_64.jsonl.gz`.

## Resident endpoint comparison

Use `--transport paired` to run the full size, mode, and scope matrix through standalone and resident transports. This Linux runner measures server high-water RSS via `/proc`. Every mode and corpus size starts a separate server and measures socket publication and a first query with a distinct primer. For each case, the runner measures one standalone request and then one warm miss plus `--rounds` repetitions on the resident server. Keyword mode sends the same number of warm requests and does zero inference. Distinct whitespace gives each case its own exact cache key. Standalone and resident responses must match byte for byte.

```sh
python3 -B -m benchmarks.performance.run --root "$scratch/fixtures" \
  --reuse-fixtures --transport paired --topics 1 --rounds 2 \
  --output "$scratch/paired.jsonl" --nunc target/release/nunc \
  --model-cache "$NUNC_MODEL_CACHE_DIR"
python3 -B -m benchmarks.performance.summarize "$scratch/paired.jsonl"
```

With `--reuse-fixtures`, indexing measurements describe a refresh of existing generated repositories and state. Omit the option and choose a fresh fixture root to measure full builds. The summarizer checks matrix and phase coverage. It reports request latency, serial throughput, and client RSS per scope, plus server RSS and cold primer latency per size and mode. In the paired report, `outside_cli` subtracts the measured CLI span on the standalone process or server from client wall time. It includes client startup and request transport for socket samples. Pages are left warm and requests run serially.

Recreate the [paired baseline](../../docs/BENCHMARK_SCALE.md#paired-standalone-and-resident-scale-matrix) tables with `python3 -B -m benchmarks.performance.summarize benchmarks/performance/results/paired-linux-x86_64.jsonl.gz`.

### Single-query probe

Use a fresh scale fixture whose index has already been built with the pinned model. The comparator starts its own foreground server, requires byte-identical JSON from both transports, and checks that warm vector requests do not reload ONNX.

```sh
python3 -B -m benchmarks.performance.compare_socket \
  --repo "$scratch/fixtures/1000/repo" --state "$scratch/fixtures/1000/state" \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --query "Verifying download integrity" --samples 5 --output "$scratch/socket.jsonl"
```

The output includes separate client wall times and server stages. The first socket request is marked cold. Socket publication happens before a model load necessarily finishes, so the first query includes any wait for model initialization. Later samples each start a fresh CLI client while the server stays alive. Use a fixture path short enough for the platform's Unix socket pathname limit.

Add `--measure-cache` for a vector-mode run that starts with a distinct primer, then measures one warm miss and repeated exact hits. The comparator validates cache events against the embedding timing stage and compares the measured query's JSON against standalone output. Server profiling emits one `nunc-cache` record per embedding lookup with boolean `hit` and `cacheable` fields. The record contains no query text.

## Source freshness comparison

Build both revisions with `search-profile`. Use the same isolated, already indexed scale fixture for both executables.

```sh
python3 -B -m benchmarks.performance.compare_freshness \
  --repo "$scratch/fixtures/100000/repo" --state "$scratch/fixtures/100000/state" \
  --before /path/to/before/nunc --after target/release/nunc \
  --model-cache "$NUNC_MODEL_CACHE_DIR" --source-file docs/decisions/note-000000.md \
  --query SPW-000000 --output "$scratch/freshness.jsonl"
```

The comparator seeds the new additive fingerprint via a keyword-only reindex, then requires current and byte-identical results from both executables in all three modes. It records total wall time and timed stages. Increase `--samples` for a larger comparison. [Measured result](../../docs/BENCHMARK_SCALE.md#source-freshness-shortcut-at-100000-chunks)

Pass `--touch-source` to test one metadata-only mismatch on the isolated fixture. The harness temporarily changes and restores the selected file's mtime. The filesystem's ctime records the change. The query must still return current, identical JSON. [Recorded comparison](../../docs/BENCHMARK_SCALE.md#changed-source-metadata)

Use `--source docs/decisions --query staging` in place of the exact-file arguments to reproduce the directory probe. [Directory measurements](../../docs/BENCHMARK_SCALE.md#indexed-directory-and-mixed-scopes)

## Journal freshness probe

Use the before binary to build the same fixture's initial index with a prepared model, then make a separate state copy. The comparator updates only the new state copy. Both binaries must have the `search-profile` feature.

```sh
scratch=$(mktemp -d target/nunc-journal.XXXXXX)
python3 -B -m benchmarks.performance.generate_journal "$scratch/repo" 2000
env NUNC_REPO_ROOT="$(realpath "$scratch/repo")" \
  NUNC_STATE_DIR="$(realpath -m "$scratch/baseline-state")" \
  NUNC_MODEL_CACHE_DIR="$NUNC_MODEL_CACHE_DIR" /path/to/before/nunc reindex
cp -a "$scratch/baseline-state" "$scratch/state"
python3 -B -m benchmarks.performance.compare_freshness \
  --repo "$scratch/repo" --before-state "$scratch/baseline-state" --state "$scratch/state" \
  --before /path/to/before/nunc --after target/release/nunc \
  --model-cache "$NUNC_MODEL_CACHE_DIR" --source .nunc/entries \
  --query WriterLock --samples 3 --output "$scratch/journal.jsonl"
```

[Recorded journal comparison](../../docs/BENCHMARK_SCALE.md#journal-body-validation)

## Idle watcher and query freshness isolation

Use a profiling build and an isolated fixture generated by the current
`benchmarks.performance.generate` module. This comparison shares one prebuilt
index across three fresh server processes per mode. It first runs with the
watcher and freshness check enabled, then disables only the watcher, then also
bypasses query freshness. It rejects changed results or a watcher refresh on
the unchanged fixture. Results are stored as SHA-256 digests.

```sh
cargo build --release --locked --features search-profile
scratch=$(mktemp -d)
python3 -B -m benchmarks.performance.generate "$scratch/repo" 1000
env NUNC_REPO_ROOT="$scratch/repo" NUNC_STATE_DIR="$scratch/state" \
  target/release/nunc reindex --source docs --no-progress
python3 -B -m benchmarks.performance.compare_watch \
  --repo "$scratch/repo" --state "$scratch/state" \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --chunks 1000 --topics 3 --samples 4 --output "$scratch/idle.jsonl"
```

The runner records first requests, first requests on subsequent query keys, and
repeated requests. It covers unfiltered, directory and exact-file search in
semantic, keyword and hybrid modes. Pass `--topics 1` for one identifier across
all scopes. Extra `--mode` and `--scope` filters narrow a run. Use more samples
before interpreting percentiles. Filesystem caches stay warm.

`nunc-profile` reports index and ledger lock wait and hold separately.
`nunc-sync` reports timestamped watcher polls and explicit reindexes, including
snapshot preparation, passage inference and SQLite commit when those stages
run. The elapsed stages can nest and should be compared individually. The
optional bypass switches require `NUNC_SEARCH_PROFILE=1` and a build compiled
with `search-profile`. Use the no-freshness experiment only with an unchanged
fixture. When the binary supports `--freshness`, the historic conditions request
`full` explicitly. A fourth condition disables the watcher and uses the
production resident freshness default. On 0.3.2 or newer it uses
`serve --no-watcher`.

[Observed results and remaining experiments](../../docs/BENCHMARK_WATCHER.md)

For the entry-only control, build a fixture using the journal generator
above with 200 memories. Add the query descriptor below to the isolated
repository's `queries.json` and index without registering sources. Run
`compare_watch --chunks 1000 --topics 1 --scope unfiltered --samples 10`
with the same path flags as the source fixture.

```json
[{"query":"WriterLock","query_kind":"identifier","filter":"unfiltered","args":[]}]
```

## Source publication and queued readers

Add `--no-watcher --mode semantic` or `--no-watcher --mode hybrid` to an
explicit publication trial to measure the production server mode. Use
`--exact-file` to restrict the probe to the edited file. The runner checks
that each result came from a complete revision and that the server emitted
no background indexing profile.

To compare the `off` and `hits` freshness modes, use the same profiling
binary and run the following command separately for each source filesystem.
The benchmark creates and cleans up an isolated Git repository beneath
`--source-root` and keeps the index in a separate temporary directory.

```sh
python3 -B -m benchmarks.performance.compare_hit_freshness \
  --nunc target/release/nunc --source-root /tmp --output /tmp/hit-freshness.jsonl
```

Measure Git command time and queued publication independently with a prepared
model and an optimized profiling binary. The runner checks that each generation
was committed by the Git queue and became visible through the resident socket.

```sh
python3 -B -m benchmarks.performance.compare_git_source_sync \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --output /tmp/git-source-sync.jsonl
```

This runner constructs its own Git repository and index with variable-length
documents and records a no-change explicit reindex. It adds, updates, and
deletes sources. The default experiment deliberately makes the writer wait
on the index lock while it owns the ledger lock so multiple client requests
can overlap that point. The watcher experiment uses ordinary publication
and checks every response for the complete old or new snapshot and the
corresponding freshness warning.

```sh
python3 -B -m benchmarks.performance.compare_sync \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --clients 4 --output "$scratch/explicit-sync.jsonl"
python3 -B -m benchmarks.performance.compare_sync \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --clients 4 --publication watcher --output "$scratch/watcher-sync.jsonl"
```

Run the explicit experiment with `--clients 1` for the single-reader control.
The runner records when it releases the injected lock. It reports client
times independently of the server profiles because concurrent client launch
and completion order can differ from service order.

Use `--publication recovery` to repeat the batch with an unavailable model
cache, verify the old snapshot remains readable, and restart with the prepared
cache. Use the separate churn runner to exercise repeated changes to one file.

```sh
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --pattern continuous --output "$scratch/churn.jsonl"
```

The other patterns are `single` and `bursts`. The output records observed
generations, edit-to-search latency, resident CPU and peak RSS. Sync profiles
include elapsed stage totals and phase windows relative to the sync sample's
start. A stage window spans its first and last invocation. Nested and repeated
stage windows can overlap and should not be added together.

## Scoped publication lock comparison

Build separate `search-profile` executables for the 0.3.1 baseline and the staged publication revision. Give each build its own Cargo target directory so the copies come from the intended checkout. The runner constructs a throwaway Git repository, restores the baseline projection before each trial, then changes one file and starts the scoped watcher.

```sh
python3 -B -m benchmarks.performance.compare_scoped \
  --before /path/to/0.3.1/nunc --after /path/to/current/nunc \
  --model-cache "$NUNC_MODEL_CACHE_DIR" --samples 3 --output "$scratch/scoped.jsonl"
```

The runner rejects identical executables and verifies byte-identical keyword search output within each pair. [Results](../../docs/SOURCE_SYNC.md#scoped-watcher-comparison)

## Adaptive watcher trials

Use the profiling build and the prepared model cache. The sustained case writes
48 revisions at 200 ms intervals while resident clients query the indexed file.
Add `--immediate` to publish on the first observation with otherwise identical
code and input. Omit `--chunks` for the varied 419-chunk source fixture.

```sh
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --pattern sustained --output "$scratch/adaptive.jsonl"
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --pattern sustained --immediate --output "$scratch/immediate.jsonl"
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --pattern sustained --chunks 1000 --output "$scratch/scale-1000.jsonl"
```

The runner validates chunk count, each returned source generation and the final
published revision. Its records include client latency, source publication
counts, edit-to-search times, and lock stages. Journal profiles use a separate
kind from the source watcher profiles.

Use the published-snapshot policy to isolate publication cost from a full
filesystem check. Repeat `--chunks` and `--pattern` to reuse a fixture across
trials at each scale. The `explicit` pattern runs a scoped sync against a
server started with `--no-watcher`. The `fanout` case edits six small files
per batch, and `large` adds a 96 KiB companion file to the edited source.
The `responsive` and `economy` tuning presets require a profiling build.
Use `--repeat 2` to run a second pass in reverse tuning order.

```sh
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --freshness published --pattern bursts --pattern continuous --pattern explicit \
  --chunks 1000 --chunks 10000 --chunks 50000 --chunks 100000 \
  --output "$scratch/publication-matrix.jsonl"
```

Use `--transport standalone` to run direct CLI queries alongside a foreground
watcher. Standalone query profiles are attached to each request. Resident
query profiles appear in server service order.

The threshold comparison used one trial per policy and workload.

```sh
python3 -B -m benchmarks.performance.compare_churn \
  --nunc target/release/nunc --model-cache "$NUNC_MODEL_CACHE_DIR" \
  --transport standalone --freshness published --chunks 1000 \
  --pattern explicit --pattern fanout --pattern large --pattern sustained \
  --tuning default --tuning responsive --tuning economy \
  --output "$scratch/thresholds.jsonl"
```

Render client percentiles, final visibility lag, embedding counts, and
reader and publisher lock timings from raw churn records. Publisher index
timings include the shared baseline reads as well as the publication lease.

```sh
python3 -B -m benchmarks.performance.summarize_churn "$scratch/publication-matrix.jsonl"
```

## Component benchmarks

The model-free Rust suite measures scoring, BLOB decoding, hashing, structural
layout, ranking and serialization separately from CLI startup and SQLite.
Run `python3 -B -m benchmarks.performance.microbench --help` for the runner.
[Coverage, baseline and comparison procedure](../../docs/BENCHMARK_COMPONENTS.md)
