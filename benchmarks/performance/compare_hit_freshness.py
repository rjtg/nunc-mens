"""Compare resident off and hits policies on a keyword-only fixture."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from benchmarks.performance.resident import resident
from benchmarks.performance.run import environment
from benchmarks.process import measure_command


LIMITS = (1, 10, 100, 1000)


def benchmark(binary, source_root, samples, emit):
    with tempfile.TemporaryDirectory(prefix="nunc-hf-", dir=source_root) as directory, \
            tempfile.TemporaryDirectory(prefix="nunc-hf-state-") as state:
        repo = Path(directory)
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        docs = repo / "docs"
        docs.mkdir()
        for number in range(max(LIMITS)):
            (docs / f"note-{number:04}.md").write_text(
                f"FreshnessMarker records published revision {number}.\n", encoding="utf-8",
            )
        env = {
            **os.environ,
            "NUNC_REPO_ROOT": str(repo),
            "NUNC_STATE_DIR": state,
            "NUNC_MODEL_CACHE_DIR": str(Path(state) / "models"),
            "NUNC_SEARCH_PROFILE": "1",
        }
        filesystem = subprocess.check_output(["stat", "-f", "-c", "%T", repo], text=True).strip()
        emit({"record": "metadata", "filesystem": filesystem, "samples": samples, **environment()})
        measure_command([binary, "reindex", "--keyword-only", "--source", "docs"], repo, env)
        queries = []
        with resident(binary, repo, env, ("--no-watcher",)) as server:
            for limit in LIMITS:
                for sample in range(samples + 1):
                    pair = ("off", "hits") if sample % 2 == 0 else ("hits", "off")
                    reference = None
                    for policy in pair:
                        command = [
                            binary, "search", "--server", "--mode", "keyword", "--json",
                            "--limit", str(limit), "--freshness", policy, "FreshnessMarker",
                        ]
                        output, _, timing = measure_command(command, repo, env)
                        response = json.loads(output)
                        sources = response.pop("source_freshness", {})
                        if len(response["results"]) != limit or response["warnings"]:
                            raise ValueError("unexpected shortlist or warnings")
                        if reference is not None and response != reference:
                            raise ValueError("freshness policy changed search results")
                        reference = response
                        expected = {hit["path"] for hit in response["results"]} if policy == "hits" else set()
                        if sources.keys() != expected or any(
                            row["status"] != "unchanged_metadata" for row in sources.values()
                        ):
                            raise ValueError("freshness checked the wrong paths")
                        queries.append({
                            "record": "query", "limit": limit, "sample": sample,
                            "policy": policy, **timing,
                        })
        for query, (stages, _) in zip(queries, server.profiles("keyword", len(queries))):
            if ("freshness" in stages) != (query["policy"] == "hits"):
                raise ValueError("search profile disagrees with policy")
            emit({**query, "stages_ns": stages})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("nunc", "source-root", "output"):
        parser.add_argument(f"--{argument}", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=10)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    with args.output.open("x", encoding="utf-8") as stream:
        benchmark(
            args.nunc.resolve(), args.source_root.resolve(), args.samples,
            lambda row: print(json.dumps(row), file=stream, flush=True),
        )


if __name__ == "__main__":
    main()
