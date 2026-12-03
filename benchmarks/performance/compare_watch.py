"""Isolate idle watcher and query freshness costs on one prebuilt index."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from benchmarks.performance.resident import resident
from benchmarks.performance.run import MODES, environment, execute
from benchmarks.process import full_freshness_args


CONDITIONS = (
    ("watch", {}),
    ("no-watch", {"NUNC_PROFILE_NO_WATCH": "1"}),
    ("no-freshness", {"NUNC_PROFILE_NO_WATCH": "1", "NUNC_PROFILE_NO_FRESHNESS": "1"}),
)


def compare(args, emit):
    env = {
        **os.environ,
        "NUNC_REPO_ROOT": str(args.repo),
        "NUNC_STATE_DIR": str(args.state),
        "NUNC_MODEL_CACHE_DIR": str(args.model_cache),
        "NUNC_SEARCH_PROFILE": "1",
    }
    for variable in ("NUNC_PROFILE_NO_WATCH", "NUNC_PROFILE_NO_FRESHNESS"):
        env.pop(variable, None)
    emit({
        "record": "metadata",
        **environment(),
        "samples": args.samples,
        "binary_sha256": hashlib.sha256(args.nunc.read_bytes()).hexdigest(),
        "scopes": args.scope,
        "modes": args.mode,
        "chunks": args.chunks,
        "topics": args.topics,
    })
    cases = json.loads((args.repo / "queries.json").read_text(encoding="utf-8"))
    references = {}
    full = full_freshness_args(args.nunc)
    has_no_watcher = b"--no-watcher" in subprocess.check_output([args.nunc, "serve", "--help"])
    conditions = [(label, ablation, full, ()) for label, ablation in CONDITIONS]
    if full:
        ablation = {} if has_no_watcher else {"NUNC_PROFILE_NO_WATCH": "1"}
        serve_args = ("--no-watcher",) if has_no_watcher else ()
        conditions.append(("published-snapshot", ablation, (), serve_args))
    for mode in args.mode:
        probes = [
            case for case in cases
            if case["query_kind"] == "identifier" and case["filter"] in args.scope
        ]
        probes = probes[:args.topics * len(args.scope)]
        if len(probes) != args.topics * len(args.scope):
            raise ValueError("query fixture lacks requested topics or scopes")
        for label, ablation, freshness, serve_args in conditions:
            rows = []
            with resident(args.nunc, args.repo, {**env, **ablation}, serve_args) as server:
                for index, case in enumerate(probes):
                    # Give each scope a distinct exact key despite shared fixture queries.
                    query = {**case, "query": case["query"] + " " * index}
                    for sample in range(args.samples + 1):
                        phase = "repeat" if sample else ("cold" if index == 0 else "first")
                        started_ns = time.time_ns()
                        out, _, measurement = execute(
                            args.nunc, args.repo, env, mode, query, remote=True, freshness_args=freshness,
                        )
                        if not measurement["hits"]:
                            raise ValueError("expected current results from an unchanged index")
                        key = (mode, index)
                        if out != references.setdefault(key, out):
                            raise ValueError(f"result mismatch in {label}, {mode}, {case['filter']}")
                        rows.append({
                            "record": "query", "mode": mode, "condition": label,
                            "scope": case["filter"], "case": index, "phase": phase, "sample": sample,
                            "started_ns": started_ns,
                            "response_sha256": hashlib.sha256(out).hexdigest(), **measurement,
                        })
            for row, (timing, cache) in zip(rows, server.profiles(mode, len(rows))):
                if cache is not None and cache["hit"] != (row["phase"] == "repeat"):
                    raise ValueError("unexpected embedding cache state")
                if label == "published-snapshot" and "freshness" in timing:
                    raise ValueError("published-snapshot search performed freshness work")
                if label in ("watch", "no-watch") and "freshness" not in timing:
                    raise ValueError("full freshness did not report its timing")
                emit({**row, "stages_ns": timing, "query_cache": cache})
            sync = [
                json.loads(line.removeprefix(b"nunc-sync "))
                for line in server.lines if line.startswith(b"nunc-sync ")
            ]
            if bool(sync) != (label == "watch"):
                raise ValueError("watcher records do not match the selected condition")
            if any(event["kind"] not in ("watch", "journal")
                   or "sync_commit" in event["stages_ns"] for event in sync):
                raise ValueError("watcher refreshed the unchanged fixture")
            for event in sync:
                emit({"record": "sync", "condition": label, "mode": mode, **event})
            emit({
                "record": "server", "condition": label, "mode": mode,
                "serve_args": serve_args,
                "startup_seconds": server.startup_seconds, "peak_rss_kib": server.peak_rss_kib,
                "cpu_seconds": server.cpu_seconds,
            })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("repo", "state", "model-cache", "nunc", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--chunks", type=int, required=True)
    parser.add_argument("--samples", type=int, default=10)
    parser.add_argument("--topics", type=int, default=3)
    parser.add_argument("--mode", action="append", choices=MODES)
    parser.add_argument("--scope", action="append", choices=("unfiltered", "directory", "file"))
    args = parser.parse_args()
    if args.samples < 1 or args.chunks < 1 or args.topics < 1:
        parser.error("chunks, samples, and topics must be positive")
    for name in ("repo", "state", "model_cache", "nunc"):
        setattr(args, name, getattr(args, name).resolve())
    args.mode = args.mode or MODES
    args.scope = args.scope or ("unfiltered", "directory", "file")
    with args.output.open("x", encoding="utf-8") as stream:
        compare(args, lambda row: print(json.dumps(row), file=stream, flush=True))


if __name__ == "__main__":
    main()
