"""Measure resident readers queued behind a deliberately overlapped source reindex."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time

from benchmarks.performance.resident import resident
from benchmarks.performance.run import environment
from benchmarks.process import full_freshness_args, measure_command


SYNC_PREFIX = b"nunc-sync "


def sync_report(diagnostics):
    reports = [
        json.loads(line[len(SYNC_PREFIX):]) for line in diagnostics.splitlines()
        if line.startswith(SYNC_PREFIX)
    ]
    if len(reports) != 1 or "sync_commit" not in reports[0]["stages_ns"]:
        raise ValueError(f"expected a completed reindex profile: {diagnostics!r}")
    return reports[0]


def write_revision(directory, revision):
    for name in ("shared", f"only-{revision}"):
        (directory / f"{name}.md").write_text(
            f"# {name}\n\nSourceSyncProbe revision {revision}. "
            "The repository stores the published manifest independently from its inputs.\n",
            encoding="utf-8",
        )


def prepare(repo):
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    sources = repo / "docs"
    sources.mkdir()
    write_revision(sources, "before")
    # Keep the query's two relevant paths distinct from the varying background.
    for folder in ("runbooks", "reference", "decisions"):
        (sources / folder).mkdir()
        for index in range(24):
            body = "".join(
                f"## Step {step}\n\nStaging task {index} verifies the {folder} manifest. "
                "Check the expected generation before retrying the interrupted step.\n\n"
                for step in range(1, 2 ** (index % 5) + 1)
            )
            (sources / folder / f"note-{index:02}.md").write_text(body, encoding="utf-8")
    return sources


def wait_for_writer(ledger_lock, writer):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if writer.poll() is not None:
            raise RuntimeError("reindex exited before acquiring the ledger lock")
        with ledger_lock.open("rb") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_SH | fcntl.LOCK_NB)
            except BlockingIOError:
                return
        time.sleep(.005)
    raise TimeoutError("reindex did not acquire the ledger lock")


@contextmanager
def overlap_writer(nunc, repo, env, ledger_lock, index_lock, emit):
    # Hold the index lock until the writer has acquired the ledger lock and
    # readers have entered. Record the injected wait independently of reindex.
    with index_lock.open("rb") as file:
        fcntl.flock(file, fcntl.LOCK_SH)
        started_ns = time.time_ns()
        with subprocess.Popen(
            [nunc, "reindex", "--no-progress"], cwd=repo, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ) as writer:
            try:
                wait_for_writer(ledger_lock, writer)
                yield lambda: fcntl.flock(file, fcntl.LOCK_UN)
                result, diagnostics = writer.communicate(timeout=90)
            finally:
                fcntl.flock(file, fcntl.LOCK_UN)
                if writer.poll() is None:
                    writer.terminate()
                    writer.wait(timeout=10)
        if writer.returncode:
            raise RuntimeError(diagnostics.decode(errors="replace"))
    report = sync_report(diagnostics)
    emit({
        "record": "refresh", "started_ns": started_ns, "index_summary": result.decode().strip(),
        "profile": report,
    })


def snapshot(data, exact_file=False):
    result = json.loads(data)
    paths = {hit["path"]: hit["text"] for hit in result["results"]}
    if len(paths) != len(result["results"]):
        raise ValueError("the fixture returned multiple chunks for one edited file")
    for revision in ("before", "after"):
        expected = {"docs/shared.md"}
        if not exact_file:
            expected.add(f"docs/only-{revision}.md")
        if set(paths) == expected and all(
            f"revision {revision}" in text for text in paths.values()
        ):
            return revision
    raise ValueError("search returned a partial or unexpected snapshot")


def overlaps_phases(report, requests):
    origin = report["started_ns"]
    return {
        stage: sum(row["started_ns"] <= origin + start and row["finished_ns"] >= origin + finish
                   for row in requests)
        for stage, (start, finish) in report["stage_windows_ns"].items()
        if stage in ("sync_prepare", "sync_chunk", "sync_embedding", "sync_commit")
    }


def measure_watcher(args, repo, env, query, change, emit):
    observed = []
    with resident(args.nunc, repo, env) as server:
        before = query()
        if before["snapshot"] != "before":
            raise ValueError("initial response differs from the prebuilt index")
        # A writer cannot snapshot the fixture between edits to the batch.
        with (repo / ".nunc/memory.lock").open("rb") as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            change()
        edited_at = time.time_ns()
        deadline = time.monotonic() + 30
        with ThreadPoolExecutor(max_workers=args.clients) as pool:
            while time.monotonic() < deadline:
                batch = list(pool.map(lambda _: query(allow_stale=True), range(args.clients)))
                observed.extend(batch)
                if all(row["snapshot"] == "after" for row in batch):
                    break
                time.sleep(.1)
            else:
                raise TimeoutError("watcher did not publish the changed snapshot")
    profiles = server.profiles("keyword", 1 + len(observed))
    first = min(row["finished_ns"] for row in observed if row["snapshot"] == "after")
    all_current = max(row["finished_ns"] for row in batch)
    sync = [
        json.loads(line[len(SYNC_PREFIX):]) for line in server.lines if line.startswith(SYNC_PREFIX)
    ]
    if not any(event["kind"] == "watch" and "sync_commit" in event["stages_ns"] for event in sync):
        raise ValueError("watcher published without a captured commit profile")
    emit({
        "record": "watcher", "edit_to_observed_seconds": (first - edited_at) / 1e9,
        "edit_to_current_batch_seconds": (all_current - edited_at) / 1e9,
        "edited_ns": edited_at, "before": before, "observed": observed, "sync_profiles": sync,
        "server_peak_rss_kib": server.peak_rss_kib, "server_cpu_seconds": server.cpu_seconds,
        "stages_ns_in_service_order": [timing for timing, _ in profiles],
    })


def measure_recovery(args, repo, env, query, change, emit):
    unavailable = {**env, "NUNC_MODEL_CACHE_DIR": str(repo.parent / "unavailable-model")}
    with resident(args.nunc, repo, unavailable) as failed:
        before = query()
        change()
        # Allow at least one full watcher interval to attempt the modified snapshot.
        time.sleep(2.5)
        stalled = query(allow_stale=True)
        if before["snapshot"] != "before" or stalled["snapshot"] != "before" or not stalled["warning"]:
            raise ValueError("the failed refresh altered the previously published snapshot")
    if not any(b"indexing pending: model unavailable" in line for line in failed.lines):
        raise ValueError("missing model did not produce the expected indexing diagnostic")
    with resident(args.nunc, repo, env) as resumed:
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            recovered = query(allow_stale=True)
            if recovered["snapshot"] == "after":
                break
            time.sleep(.10)
        else:
            raise TimeoutError("the restarted watcher did not publish the pending source changes")
    emit({"record": "recovery", "before": before, "stalled": stalled, "recovered": recovered,
          "server_peak_rss_kib": resumed.peak_rss_kib})


def compare(args, scratch, emit):
    repo = scratch / "repo"
    sources = prepare(repo)
    state = scratch / "state"
    env = {
        **os.environ,
        "NUNC_REPO_ROOT": str(repo),
        "NUNC_STATE_DIR": str(state),
        "NUNC_MODEL_CACHE_DIR": str(args.model_cache),
        "NUNC_SEARCH_PROFILE": "1",
    }
    env.pop("NUNC_PROFILE_NO_FRESHNESS", None)
    env.pop("NUNC_PROFILE_NO_WATCH", None)
    if args.publication == "explicit" and not args.no_watcher:
        env["NUNC_PROFILE_NO_WATCH"] = "1"
    out, _, timing = measure_command(
        [args.nunc, "reindex", "--source", "docs", "--no-progress"], repo, env
    )
    emit({"record": "initial-index", "index_summary": out.decode().strip(), **timing})
    unchanged, diagnostics, timing = measure_command(
        [args.nunc, "reindex", "--no-progress"], repo, env
    )
    report = sync_report(diagnostics)
    if not unchanged.endswith(b"(0 embedded, 0 deleted)\n"):
        raise ValueError("the unchanged explicit reindex changed indexed chunks")
    emit({"record": "unchanged-index", **timing, "profile": report,
          "index_summary": unchanged.decode().strip()})
    index_lock, = state.glob("*/index.lock")
    ledger_lock = repo / ".nunc/memory.lock"

    freshness = () if args.no_watcher else full_freshness_args(args.nunc)
    scope = ("--source-file", "docs/shared.md") if args.exact_file else ("--source", "docs")
    command = [args.nunc, "search", "--server", "--mode", args.mode, "--json", "--limit", "2",
               *freshness, *scope, "--", "SourceSyncProbe"]

    def query(allow_stale=False):
        started_ns = time.time_ns()
        out, _, timing = measure_command(command, repo, env)
        finished_ns = time.time_ns()
        warnings = json.loads(out)["warnings"]
        allowed = "Index needs refresh; run nunc reindex --keyword-only or wait for nunc serve"
        if warnings and (not allow_stale or warnings != [allowed]):
            raise ValueError(f"unexpected search warnings: {warnings!r}")
        revision = snapshot(out, args.exact_file)
        if allow_stale and bool(warnings) != (revision == "before"):
            raise ValueError("freshness warning does not match the observed revision")
        return {
            "started_ns": started_ns, "finished_ns": finished_ns, "snapshot": revision,
            "warning": bool(warnings), **timing,
        }

    def change():
        write_revision(sources, "after")
        (sources / "only-before.md").unlink()

    if args.publication == "watcher":
        measure_watcher(args, repo, env, query, change, emit)
        return
    if args.publication == "recovery":
        measure_recovery(args, repo, env, query, change, emit)
        return

    serve_args = ("--no-watcher",) if args.no_watcher else ()
    with resident(args.nunc, repo, env, serve_args) as server:
        before = query()
        if before["snapshot"] != "before":
            raise ValueError("initial response differs from the prebuilt index")
        change()
        refresh = []
        with overlap_writer(args.nunc, repo, env, ledger_lock, index_lock, refresh.append) as release:
            barrier = threading.Barrier(args.clients + 1, timeout=30)

            def reader():
                barrier.wait()
                return query()

            with ThreadPoolExecutor(max_workers=args.clients) as pool:
                queued = [pool.submit(reader) for _ in range(args.clients)]
                try:
                    barrier.wait()
                    time.sleep(args.hold_ms / 1000)
                finally:
                    released_ns = time.time_ns()
                    release()
                responses = [future.result() for future in queued]
        after = query()
        if any(row["snapshot"] != "after" for row in [*responses, after]):
            raise ValueError("successful refresh did not publish exactly one new snapshot")
    record, = refresh
    phase_overlap = overlaps_phases(record["profile"], responses)
    if len(phase_overlap) != 4 or any(count != args.clients for count in phase_overlap.values()):
        raise ValueError("the controlled queries did not overlap every write phase")
    emit(record)
    if args.no_watcher and any(line.startswith(SYNC_PREFIX) for line in server.lines):
        raise ValueError("background index work ran despite --no-watcher")
    profiles = server.profiles(args.mode, args.clients + 2)
    if not any(timing["ledger_lock_wait"] >= args.hold_ms * 500_000
               for timing, _ in profiles[1:-1]):
        raise ValueError("no query measurably overlapped the controlled lock hold")
    emit({
        "record": "readers", "before": before, "queued": responses, "after": after,
        "released_ns": released_ns, "server_peak_rss_kib": server.peak_rss_kib,
        "server_cpu_seconds": server.cpu_seconds, "phase_overlap": phase_overlap,
        # The socket serializes requests, and launch and service order can differ.
        "stages_ns_in_service_order": [timing for timing, _ in profiles],
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("model-cache", "nunc", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--clients", type=int, default=4)
    parser.add_argument("--hold-ms", type=int, default=300)
    parser.add_argument("--publication", choices=("explicit", "watcher", "recovery"), default="explicit")
    parser.add_argument("--mode", choices=("keyword", "semantic", "hybrid"), default="keyword")
    parser.add_argument("--no-watcher", action="store_true", help="use serve --no-watcher with explicit publication")
    parser.add_argument("--exact-file", action="store_true", help="restrict queries to the shared file")
    args = parser.parse_args()
    if not 1 <= args.clients <= 8 or args.hold_ms < 100:
        parser.error("use 1–8 clients and a hold of at least 100 milliseconds")
    if args.publication != "explicit" and (args.no_watcher or args.exact_file or args.mode != "keyword"):
        parser.error("--no-watcher, --exact-file and vector modes require explicit publication")
    args.nunc = args.nunc.resolve()
    args.model_cache = args.model_cache.resolve()
    with tempfile.TemporaryDirectory(prefix="nunc-sync-") as directory:
        with args.output.open("x", encoding="utf-8") as stream:
            def emit(row):
                print(json.dumps(row), file=stream, flush=True)

            emit({"record": "metadata", "clients": args.clients, "hold_ms": args.hold_ms,
                  "publication": args.publication, "no_watcher": args.no_watcher, "mode": args.mode,
                  "exact_file": args.exact_file,
                  **environment()})
            compare(args, Path(directory), emit)


if __name__ == "__main__":
    main()
