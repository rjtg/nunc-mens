"""Measure watcher publication during single, burst, and sustained source edits."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import tempfile
import time

from benchmarks.performance.compare_sync import prepare, SYNC_PREFIX
from benchmarks.performance.generate import generate
from benchmarks.performance.resident import resident
from benchmarks.performance.run import environment
from benchmarks.process import full_freshness_args, measure_command


PATTERNS = {
    "single": (1, 0.0, 0),
    "bursts": (12, .03, 4),
    "continuous": (24, .20, 0),
    "sustained": (48, .20, 0),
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
        timestamps[generation] = replace_source(repo, source, generation)
        if generation < count:
            time.sleep(2.2 if burst and generation % burst == 0 else interval)
    return timestamps


def run_trial(args, temp, emit):
    repo = temp / "repo"
    if args.chunks is None:
        target = prepare(repo) / "shared.md"
    else:
        generate(repo, args.chunks - 1, False)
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
    if args.immediate:
        env["NUNC_PROFILE_WATCH_IMMEDIATE"] = "1"
    index, _, start_cost = measure_command(
        [args.nunc, "reindex", "--source", "docs", "--no-progress"], repo, env
    )
    if args.chunks is not None and not index.startswith(f"Indexed {args.chunks} chunks ".encode()):
        raise ValueError(f"unexpected fixture chunk count: {index.decode().strip()}")
    emit({"record": "index", "summary": index.decode().strip(), **start_cost})
    max_generation = PATTERNS[args.pattern][0]
    command = [
        args.nunc, "search", "--server", "--mode", "keyword", "--json",
        *full_freshness_args(args.nunc), "--source-file", "docs/shared.md", "--", "ChurnMarker",
    ]

    def query():
        started_at = time.time_ns()
        out, _, cost = measure_command(command, repo, env)
        finished_at = time.time_ns()
        result = json.loads(out)
        hits = result["results"]
        if len(hits) != 1 or hits[0]["path"] != "docs/shared.md":
            raise ValueError("watcher search returned an incomplete source snapshot")
        generation_text = hits[0]["text"].partition("ChurnMarker generation ")[2]
        generation, suffix = generation_text.split(maxsplit=1)
        if suffix.strip() != "validated." or not 0 <= int(generation) <= max_generation:
            raise ValueError("unexpected indexed generation")
        return {
            "started_ns": started_at, "finished_ns": finished_at, "generation": int(generation),
            "has_warning": bool(result["warnings"]), **cost,
        }

    with resident(args.nunc, repo, env) as server:
        initial = query()
        if initial["generation"] != 0 or initial["has_warning"]:
            raise ValueError("initial fixture is not current")
        observations = []
        deadline = time.monotonic() + 60
        floor = 0
        with ThreadPoolExecutor(max_workers=args.clients + 1) as pool:
            writer = pool.submit(edit, repo, target, args.pattern)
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
    profiles = server.profiles("keyword", 1 + len(observations))
    sync = [
        json.loads(line[len(SYNC_PREFIX):]) for line in server.lines if line.startswith(SYNC_PREFIX)
    ]
    if not any("sync_commit" in event["stages_ns"] for event in sync):
        raise ValueError("no watcher publication was measured")
    first = {}
    for row in observations:
        generation = row["generation"]
        if generation:
            first[generation] = min(first.get(generation, row["finished_ns"]), row["finished_ns"])
    emit({
        "record": "watcher", "edit_ns_by_generation": timestamps,
        "bytes_written": len(timestamps) * target.stat().st_size,
        "latency_seconds_by_observed_generation": {
            generation: (finished_at - timestamps[generation]) / 1e9
            for generation, finished_at in first.items()
        },
        "polls": observations, "sync_profiles": sync,
        "stages_ns_in_service_order": [timing for timing, _ in profiles],
        "server_peak_rss_kib": server.peak_rss_kib,
        "server_cpu_seconds": server.cpu_seconds,
        "publication_reports": [line.decode() for line in server.lines if line.startswith(b"Indexed ")],
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("model-cache", "nunc", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--pattern", choices=PATTERNS, required=True)
    parser.add_argument("--chunks", type=int, help="use a flat one-chunk-per-file scale fixture")
    parser.add_argument("--immediate", action="store_true", help="use the profiling build's immediate watcher ablation")
    parser.add_argument("--clients", type=int, default=4, choices=range(1, 9))
    args = parser.parse_args()
    if args.chunks is not None and args.chunks < 2:
        parser.error("--chunks must be at least 2")
    args.model_cache = args.model_cache.resolve()
    args.nunc = args.nunc.resolve()
    with tempfile.TemporaryDirectory(prefix="nunc-churn-") as directory:
        with args.output.open("x", encoding="utf-8") as file:
            def emit(row):
                print(json.dumps(row), file=file, flush=True)

            emit({"record": "metadata", "pattern": args.pattern, "clients": args.clients,
                  "requested_chunks": args.chunks, "immediate": args.immediate,
                  **environment()})
            run_trial(args, Path(directory), emit)


if __name__ == "__main__":
    main()
