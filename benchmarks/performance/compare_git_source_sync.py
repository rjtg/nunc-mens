"""Measure time spent in Git separately from queued source publication."""

import argparse
import json
import os
from pathlib import Path
import tempfile
import time

from benchmarks.performance.resident import resident
from benchmarks.performance.run import environment
from benchmarks.process import measure_command


def compare(binary, model_cache, samples, emit):
    with tempfile.TemporaryDirectory(prefix="nunc-hook-") as directory:
        scratch = Path(directory)
        repo = scratch / "repo"
        repo.mkdir()
        env = {
            **os.environ,
            "NUNC_REPO_ROOT": str(repo),
            "NUNC_STATE_DIR": str(scratch / "state"),
            "NUNC_MODEL_CACHE_DIR": str(model_cache),
            "NUNC_SEARCH_PROFILE": "1",
        }

        def git(*args):
            return measure_command(
                ["git", "-c", "user.name=Benchmark", "-c", "user.email=bench@example.test", *args],
                repo, env,
            )

        def nunc(*args):
            return measure_command([binary, *args], repo, env)

        def write(path, generation):
            path.write_text(f"SyncHookProbe describes published revision {generation}.\n", encoding="utf-8")

        git("init", "-q")
        docs = repo / "docs"
        docs.mkdir()
        source, control = docs / "publication.md", repo / "control.md"
        write(source, 0)
        write(control, 0)
        git("add", "docs", "control.md")
        git("commit", "-qm", "Initial publication")
        nunc("reindex", "--source", "docs", "--no-progress")
        nunc("git", "source-hook", "install", "--event", "post-commit")
        queue = repo / ".nunc/search-runtime/source-sync.json"
        observations = []
        with resident(binary, repo, env) as server:
            for generation in range(1, samples + 1):
                write(control, generation)
                git("add", "control.md")
                _, _, baseline = git("-c", f"core.hooksPath={scratch / 'absent'}",
                                     "commit", "-qm", "Update the control")
                write(source, generation)
                git("add", "docs/publication.md")
                commit_started = time.time_ns()
                _, stderr, hooked = git("commit", "-qm", "Update the registered source")
                commit_finished = time.time_ns()
                if b"could not be queued" in stderr:
                    raise ValueError(f"Git hook failed to queue: {stderr!r}")
                for _ in range(160):
                    output, _, _ = nunc("search", "--server", "--mode", "keyword",
                                        "--json", "--limit", "1", "SyncHookProbe")
                    hits = json.loads(output)["results"]
                    if len(hits) != 1 or hits[0]["path"] != "docs/publication.md":
                        raise ValueError("unexpected source results")
                    if f"revision {generation}." in hits[0]["text"] and not queue.exists():
                        break
                    time.sleep(.025)
                else:
                    raise TimeoutError("Git-triggered publication did not appear")
                observed = time.time_ns()
                observations.append({
                    "record": "publication",
                    "generation": generation,
                    "commit_started_ns": commit_started,
                    "commit_finished_ns": commit_finished,
                    "seen_ns": observed,
                    "control_seconds": baseline["seconds"],
                    "hooked_seconds": hooked["seconds"],
                    "after_commit_seconds": (observed - commit_finished) / 1e9,
                })
        profiles = [
            json.loads(line.removeprefix(b"nunc-sync "))
            for line in server.lines if line.startswith(b"nunc-sync ")
        ]
        publications = [
            row for row in profiles
            if row["kind"] == "git-source" and "sync_commit" in row["stages_ns"]
        ]
        if len(publications) != len(observations):
            raise ValueError("not every generation was published by the Git queue")
        emit({"record": "metadata", "samples": samples, **environment()})
        for observation, profile in zip(observations, publications):
            emit({**observation, "profile": profile})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("nunc", "model-cache", "output"):
        parser.add_argument(f"--{argument}", required=True, type=Path)
    parser.add_argument("--samples", type=int, default=6)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    with args.output.open("x", encoding="utf-8") as stream:
        compare(args.nunc.resolve(), args.model_cache.resolve(), args.samples,
                lambda row: print(json.dumps(row), file=stream, flush=True))


if __name__ == "__main__":
    main()
