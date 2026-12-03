"""Compare the time a scoped watcher holds locks before and after staged publication."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from benchmarks.performance.compare_sync import SYNC_PREFIX, prepare
from benchmarks.performance.run import environment
from benchmarks.process import measure_command


TARGET = "docs/shared.md"


def watch(binary, repo, env):
    command = [binary, "watch", "--source", TARGET]
    with tempfile.TemporaryFile() as logs:
        started = time.monotonic()
        with subprocess.Popen(command, cwd=repo, env=env, stdout=subprocess.DEVNULL,
                              stderr=logs, stdin=subprocess.DEVNULL) as child:
            try:
                while (elapsed := time.monotonic() - started) < 60:
                    lines = os.pread(logs.fileno(), 1024 * 1024, 0).split(b"\n")[:-1]
                    profiles = [json.loads(line[len(SYNC_PREFIX):]) for line in lines
                                if line.startswith(SYNC_PREFIX)]
                    refreshed = [event for event in profiles
                                 if "sync_embedding" in event["stages_ns"]]
                    if refreshed:
                        report, = refreshed
                        return elapsed, report
                    if child.poll() is not None:
                        raise RuntimeError(f"watcher exited unexpectedly: {lines!r}")
                    time.sleep(.025)
                raise TimeoutError("no scoped refresh profile was reported")
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait()
                        raise


def compare(args, scratch, emit):
    binaries = {"before": args.before, "after": args.after}
    checksums = {label: hashlib.sha256(binary.read_bytes()).hexdigest()
                 for label, binary in binaries.items()}
    if len(set(checksums.values())) != len(binaries):
        raise ValueError("the before and after executables are identical")
    repo = scratch / "repo"
    prepare(repo)
    target = repo / TARGET
    initial = target.read_bytes()
    env = {
        **os.environ,
        "NUNC_REPO_ROOT": str(repo),
        "NUNC_STATE_DIR": str(scratch / "state"),
        "NUNC_MODEL_CACHE_DIR": str(args.model_cache),
        "NUNC_SEARCH_PROFILE": "1",
    }
    emit({
        "record": "metadata", "samples": args.samples, **environment(),
        "binary_sha256": checksums,
    })
    for sample in range(args.samples):
        references = []
        order = ["before", "after"] if sample % 2 == 0 else ["after", "before"]
        for label in order:
            target.write_bytes(initial)
            measure_command([args.before, "reindex", "--source", "docs", "--no-progress"], repo, env)
            target.write_text(
                "# Manifest publication\n\n"
                + "\n".join(f"## Procedure {i}\n\n"
                            + ("StagedPublicationMarker guards the versioned worktree manifest. " * 25)
                            + f"Use the retry lane numbered {i} for this file.\n"
                            for i in range(12)),
                encoding="utf-8",
            )
            binary = binaries[label]
            seconds, profile = watch(binary, repo, env)
            stdout, _, _ = measure_command(
                [binary, "search", "--mode", "keyword", "--json", "--source-file", TARGET,
                 "StagedPublicationMarker"], repo, env
            )
            result = json.loads(stdout)
            if result["warnings"] or not result["results"]:
                raise ValueError(f"{label} run did not publish the changed source")
            references.append(stdout)
            emit({"record": "refresh", "sample": sample, "variant": label, "seconds": seconds,
                  "profile": profile, "query_sha256": hashlib.sha256(stdout).hexdigest(),
                  "source_bytes": target.stat().st_size})
        if references[0] != references[1]:
            raise ValueError("the two scoped watchers published different results")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "model-cache", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=3)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    for name in ("before", "after", "model_cache"):
        setattr(args, name, getattr(args, name).resolve())
    with tempfile.TemporaryDirectory(prefix="nunc-scope-") as directory:
        with args.output.open("x", encoding="utf-8") as file:
            def emit(row):
                print(json.dumps(row), file=file, flush=True)

            compare(args, Path(directory), emit)


if __name__ == "__main__":
    main()
