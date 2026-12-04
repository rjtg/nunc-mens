"""Measure watcher publication during single, burst, and sustained source edits."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from benchmarks.performance.compare_sync import prepare, SYNC_PREFIX
from benchmarks.performance.generate import generate
from benchmarks.performance.resident import resident
from benchmarks.performance.run import environment, read_profile
from benchmarks.process import full_freshness_args, measure_command


PATTERNS = {
    "single": (1, 0.0, 0),
    "bursts": (12, .03, 4),
    "continuous": (24, .20, 0),
    "sustained": (48, .20, 0),
    "fanout": (12, .03, 4),
    "large": (12, .03, 4),
    "explicit": (1, 0.0, 0),
}


def replace_source(repo, source, generation):
    pending = repo / "pending.md"
    pending.write_text(
        f"# Manifest publication\n\nChurnMarker generation {generation:04d} validated.\n",
        encoding="utf-8",
    )
    pending.replace(source)
    return time.time_ns()


def edit(repo, source, pattern):
    count, interval, burst = PATTERNS[pattern]
    timestamps = {}
    for generation in range(1, count + 1):
        if pattern == "fanout":
            for path in sidecars(source, pattern):
                path.write_text(f"Batch peer publication {generation}.\n", encoding="utf-8")
        if pattern == "large":
            path, = sidecars(source, pattern)
            path.write_text(f"Batch publication {generation}.\n" + " " * (96 * 1024), encoding="utf-8")
        timestamps[generation] = replace_source(repo, source, generation)
        if generation < count:
            time.sleep(2.2 if burst and generation % burst == 0 else interval)
    return timestamps


def sidecars(target, pattern):
    return [target.with_name(f"batch-peer-{i}.md") for i in
            range({"fanout": 5, "large": 1}.get(pattern, 0))]


def fixture(args, temp, chunks, emit):
    repo = temp / "repo"
    if chunks is None:
        target = prepare(repo) / "shared.md"
    else:
        generate(repo, chunks - 1, False)
        target = repo / "docs" / "shared.md"
    replace_source(repo, target, 0)
    env = {
        **os.environ,
        "NUNC_REPO_ROOT": str(repo),
        "NUNC_STATE_DIR": str(temp / "state"),
        "NUNC_MODEL_CACHE_DIR": str(args.model_cache),
        "NUNC_SEARCH_PROFILE": "1",
    }
    env.pop("NUNC_PROFILE_NO_WATCH", None)
    env.pop("NUNC_PROFILE_NO_FRESHNESS", None)
    env.pop("NUNC_PROFILE_WATCH_IMMEDIATE", None)
    env.pop("NUNC_PROFILE_WATCH_TUNING", None)
    index, _, start_cost = measure_command(
        [args.nunc, "reindex", "--source", "docs", "--no-progress"], repo, env
    )
    if chunks is not None and not index.startswith(f"Indexed {chunks} chunks ".encode()):
        raise ValueError(f"unexpected fixture chunk count: {index.decode().strip()}")
    emit({"record": "index", "summary": index.decode().strip(), **start_cost})
    return repo, target, env


def run_trial(args, repo, target, env, pattern, tuning, emit):
    env = dict(env)
    if tuning == "immediate":
        env["NUNC_PROFILE_WATCH_IMMEDIATE"] = "1"
    elif tuning != "default":
        env["NUNC_PROFILE_WATCH_TUNING"] = tuning
    max_generation = PATTERNS[pattern][0]
    remote = args.transport == "resident"
    freshness = full_freshness_args(args.nunc) if args.freshness == "full" else ("--freshness", "off")
    command = [
        args.nunc, "search", *(("--server",) if remote else ()), "--mode", "keyword", "--json",
        *freshness, "--source-file", "docs/shared.md", "--", "ChurnMarker",
    ]

    def query():
        started_at = time.time_ns()
        out, stderr, cost = measure_command(command, repo, env)
        finished_at = time.time_ns()
        result = json.loads(out)
        hits = result["results"]
        if len(hits) != 1 or hits[0]["path"] != "docs/shared.md":
            raise ValueError("watcher search returned an incomplete source snapshot")
        generation_text = hits[0]["text"].partition("ChurnMarker generation ")[2]
        generation, suffix = generation_text.split(maxsplit=1)
        if suffix.strip() != "validated." or not 0 <= int(generation) <= max_generation:
            raise ValueError("unexpected indexed generation")
        row = {
            "started_ns": started_at, "finished_ns": finished_at, "generation": int(generation),
            "has_warning": bool(result["warnings"]), **cost,
        }
        if not remote:
            row["stages_ns"] = read_profile(stderr)
        return row

    explicit = pattern == "explicit"
    manual = {}

    def write():
        timestamps = edit(repo, target, pattern)
        if explicit:
            out, stderr, timing = measure_command(
                [args.nunc, "sync", "--source-file", "docs/shared.md", "--json"], repo, env,
            )
            manual.update(report=json.loads(out), timing=timing, sync_profiles=sync_rows(stderr.splitlines()))
        return timestamps

    with resident(args.nunc, repo, env, ("--no-watcher",) if explicit else (), search_socket=remote) as server:
        initial = query()
        if initial["generation"] != 0 or initial["has_warning"]:
            raise ValueError("initial fixture is not current")
        observations = []
        deadline = time.monotonic() + 90
        floor = 0
        with ThreadPoolExecutor(max_workers=args.clients + 1) as pool:
            writer = pool.submit(write)
            while time.monotonic() < deadline:
                if writer.done():
                    timestamps = writer.result()
                batch = list(pool.map(lambda _: query(), range(args.clients)))
                if any(row["generation"] < floor for row in batch):
                    raise ValueError("an old generation reappeared after publication")
                observations.extend(batch)
                floor = max(row["generation"] for row in batch)
                if all(row["generation"] == max_generation and not row["has_warning"] for row in batch):
                    timestamps = writer.result()
                    break
                time.sleep(.10)
            else:
                raise TimeoutError("watcher never published the last edit")
    sync = manual["sync_profiles"] if explicit else sync_rows(server.lines)
    if not any("sync_commit" in event["stages_ns"] for event in sync):
        raise ValueError("no watcher publication was measured")
    first = {}
    for row in observations:
        generation = row["generation"]
        if generation:
            first[generation] = min(first.get(generation, row["finished_ns"]), row["finished_ns"])
    report = {
        "record": "watcher", "pattern": pattern, "tuning": tuning, "edit_ns_by_generation": timestamps,
        "estimated_bytes_written": len(timestamps) * sum(
            path.stat().st_size for path in [target, *sidecars(target, pattern)]
        ),
        "latency_seconds_by_observed_generation": {
            generation: (finished_at - timestamps[generation]) / 1e9
            for generation, finished_at in first.items()
        },
        "polls": observations, "sync_profiles": sync,
        "server_peak_rss_kib": server.peak_rss_kib,
        "server_cpu_seconds": server.cpu_seconds,
        "publication_reports": [line.decode() for line in server.lines if line.startswith(b"Indexed ")],
        "manual": manual,
    }
    if remote:
        profiles = server.profiles("keyword", 1 + len(observations))
        report["stages_ns_in_service_order"] = [timing for timing, _ in profiles]
    emit(report)


def sync_rows(lines):
    return [json.loads(line[len(SYNC_PREFIX):]) for line in lines if line.startswith(SYNC_PREFIX)]


def reset(args, repo, target, env, pattern):
    replace_source(repo, target, 0)
    paths = [target, *sidecars(target, pattern)]
    command = [args.nunc, "sync", "--json"]
    for path in paths:
        if path != target:
            path.unlink(missing_ok=True)
        command.extend(["--source-file", str(path.relative_to(repo))])
    measure_command(command, repo, env)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("model-cache", "nunc", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--pattern", choices=PATTERNS, action="append", required=True)
    parser.add_argument("--chunks", type=int, action="append", help="use a flat one-chunk-per-file scale fixture")
    parser.add_argument("--immediate", action="store_true", help="use the profiling build's immediate watcher ablation")
    parser.add_argument("--tuning", choices=("default", "immediate", "responsive", "economy"), action="append")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--freshness", choices=("full", "published"), default="full")
    parser.add_argument("--transport", choices=("resident", "standalone"), default="resident")
    parser.add_argument("--clients", type=int, default=4, choices=range(1, 9))
    args = parser.parse_args()
    if args.chunks is not None and any(chunks < 2 for chunks in args.chunks):
        parser.error("--chunks must be at least 2")
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    if args.immediate and args.tuning:
        parser.error("choose --immediate or --tuning")
    args.model_cache = args.model_cache.resolve()
    args.nunc = args.nunc.resolve()
    with args.nunc.open("rb") as binary:
        binary_sha256 = hashlib.file_digest(binary, "sha256").hexdigest()
    with args.output.open("x", encoding="utf-8") as file:
        def emit(row):
            print(json.dumps(row), file=file, flush=True)

        tunings = args.tuning or (["immediate"] if args.immediate else ["default"])
        for chunks in args.chunks or [None]:
            with tempfile.TemporaryDirectory(prefix="nunc-churn-") as directory:
                emit({"record": "metadata", "patterns": args.pattern, "clients": args.clients,
                      "requested_chunks": chunks, "tunings": tunings, "freshness": args.freshness,
                      "repeats": args.repeat, "transport": args.transport, "binary_sha256": binary_sha256,
                      **environment()})
                repo, target, env = fixture(args, Path(directory), chunks, emit)
                previous = None
                for trial in range(args.repeat):
                    for pattern in args.pattern:
                        candidates = ["default"] if pattern == "explicit" else tunings
                        order = candidates if trial % 2 == 0 else reversed(candidates)
                        for tuning in order:
                            if previous is not None:
                                reset(args, repo, target, env, previous)
                            run_trial(args, repo, target, env, pattern, tuning, emit)
                            previous = pattern


if __name__ == "__main__":
    main()
