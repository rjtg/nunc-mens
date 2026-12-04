"""Run optimized component benchmarks and compare their measured noise."""

import argparse
from collections import defaultdict
import gzip
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess

from benchmarks.performance.run import environment
from benchmarks.performance.summarize import tail
from benchmarks.process import measure_command


PROTOCOL = 2
SELECTOR = "microbench::sample"
PREFIX = b"nunc-micro "
MIN_CHANGE = .05
BUILD = ("test", "--release", "--lib", "--locked", "--no-run", "--message-format=json")
COMPATIBILITY = ("protocol", "platform", "cpu", "affinity", "rustc", "cargo", "flags", "samples", "runs")
CLOCKS = {"cpu": "cpu_ns", "wall": "elapsed_ns"}


def build(workspace, offline):
    flags = [*BUILD, *(("--offline",) if offline else ())]
    output = subprocess.check_output(["cargo", *flags], cwd=workspace, text=True)
    binaries = [
        row["executable"] for row in map(json.loads, output.splitlines())
        if row.get("reason") == "compiler-artifact" and row["target"]["kind"] == ["lib"]
        and row["target"]["name"] == "nunc_mens" and row["profile"]["test"] and row["executable"]
    ]
    if len(binaries) != 1:
        raise ValueError("could not identify the optimized nunc library test executable")
    return Path(binaries[0])


def sample(binary, workspace, case, samples):
    env = {**os.environ, "NUNC_MICRO_CASE": case, "NUNC_MICRO_SAMPLES": str(samples)}
    out, _, usage = measure_command(
        [binary, SELECTOR, "--ignored", "--exact", "--nocapture", "--test-threads=1"],
        workspace, env,
    )
    results = [json.loads(line.split(PREFIX, 1)[1]) for line in out.splitlines() if PREFIX in line]
    if len(results) != 1:
        raise ValueError(f"{case} must emit exactly one benchmark record")
    return results[0], usage["peak_rss_kib"]


def run(args):
    workspace = args.workspace.resolve()

    def command(*words):
        return subprocess.check_output(words, cwd=workspace, text=True).strip()

    binary = build(workspace, args.offline)
    names, _ = sample(binary, workspace, "list", args.samples)
    cases = args.case or names
    if len(cases) != len(set(cases)) or set(cases) - set(names):
        raise ValueError("benchmark case selection contains duplicates or unknown names")
    flags = {
        key: hashlib.sha256(value.encode()).hexdigest()
        for key, value in os.environ.items()
        if key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS") or key.startswith("CARGO_PROFILE_RELEASE_")
    }

    with args.output.open("x", encoding="utf-8") as file, binary.open("rb") as artifact:
        def emit(row):
            print(json.dumps(row), file=file, flush=True)

        emit({
            "record": "metadata", "protocol": PROTOCOL, **environment(),
            "affinity": sorted(os.sched_getaffinity(0)),
            "rustc": command(os.environ.get("RUSTC", "rustc"), "-Vv"),
            "cargo": command("cargo", "-V"),
            "flags": flags, "build": BUILD, "commit": command("git", "rev-parse", "HEAD"),
            "tracked_dirty": bool(command("git", "status", "--porcelain", "--untracked-files=no")),
            "binary_sha256": hashlib.file_digest(artifact, "sha256").hexdigest(),
            "samples": args.samples, "runs": args.runs, "cases": sorted(cases),
        })
        for repetition in range(args.runs):
            order = cases if repetition % 2 == 0 else reversed(cases)
            for case in order:
                data, rss = sample(binary, workspace, case, args.samples)
                emit({"record": "sample", "case": case, "run": repetition, "peak_rss_kib": rss, **data})


def read(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as file:
        meta = json.loads(next(file))
        groups = defaultdict(list)
        for line in file:
            row = json.loads(line)
            if row["record"] != "sample":
                raise ValueError(f"{path} has an unexpected measurement record")
            groups[row["case"]].append(row)
    if meta["record"] != "metadata" or meta["protocol"] != PROTOCOL:
        raise ValueError(f"{path} has an unsupported benchmark format")
    if set(groups) != set(meta["cases"]):
        raise ValueError(f"{path} is missing one or more requested cases")
    for case, rows in groups.items():
        count = meta["runs"]
        if len(rows) != count or {row["run"] for row in rows} != set(range(count)):
            raise ValueError(f"{path} is missing independent runs for {case}")
        if len({fixture(row) for row in rows}) != 1 or any(
            row["iterations"] < 1 or row["units"] < 1
            or any(len(row[key]) != meta["samples"] or min(row[key], default=0) <= 0
                   for key in CLOCKS.values())
            for row in rows
        ):
            raise ValueError(f"{path} contains invalid samples for {case}")
    return meta, groups


def fixture(row):
    return tuple(row[key] for key in ("unit", "units", "iterations", "warmup"))


def distribution(rows, clock="cpu"):
    return [ns / row["iterations"] for row in rows for ns in row[CLOCKS[clock]]]


def compare(before, after, clock="cpu"):
    if fixture(before[0]) != fixture(after[0]):
        raise ValueError("benchmark fixture changed")
    if len(before) < 2 or len(after) < 2:
        raise ValueError("a comparison requires at least two independent runs")
    before_medians = [median(distribution([row], clock)) for row in before]
    after_medians = [median(distribution([row], clock)) for row in after]
    old, new = median(distribution(before, clock)), median(distribution(after, clock))
    spread = max(
        (max(values) - min(values)) / median(values)
        for values in (before_medians, after_medians)
    )
    threshold = max(MIN_CHANGE, 2 * spread)
    change = new / old - 1
    result = "inconclusive"
    if change > threshold and min(after_medians) > max(before_medians):
        result = "slower"
    elif change < -threshold and max(after_medians) < min(before_medians):
        result = "faster"
    return change, threshold, result


def report(path, candidate, clock):
    baseline, cases = read(path)
    print(f"Baseline `{baseline['commit'][:12]}` · {baseline['cpu']} · {clock} clock")
    if candidate is None:
        print("| Case | p50 µs | p95 µs | p99 µs | Units/s | Peak RSS MiB | Run median spread |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
        for case, rows in sorted(cases.items()):
            times = distribution(rows, clock)
            middle = median(times)
            medians = [median(distribution([row], clock)) for row in rows]
            spread = (max(medians) - min(medians)) / median(medians)
            print(f"| {case} | {middle/1e3:.2f} | {tail(times, .95)/1e3:.2f} | "
                  f"{tail(times, .99)/1e3:.2f} | {rows[0]['units']*1e9/middle:,.0f} {rows[0]['unit']} | "
                  f"{max(row['peak_rss_kib'] for row in rows)/1024:.1f} | {spread:.1%} |")
        return
    other, changes = read(candidate)
    unequal = [key for key in COMPATIBILITY if baseline[key] != other[key]]
    if unequal or cases.keys() != changes.keys():
        raise ValueError(f"incompatible measurements ({', '.join(unequal) or 'case selection'})")
    print(f"Candidate `{other['commit'][:12]}`")
    print("| Case | Median change | Required difference | Signal |")
    print("| --- | ---: | ---: | --- |")
    for case, rows in sorted(cases.items()):
        change, threshold, signal = compare(rows, changes[case], clock)
        print(f"| {case} | {change:+.1%} | {threshold:.1%} | {signal} |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    collect = commands.add_parser("run")
    collect.add_argument("--workspace", type=Path, default=Path.cwd())
    collect.add_argument("--output", type=Path, required=True)
    collect.add_argument("--case", action="append")
    collect.add_argument("--runs", type=int, default=3)
    collect.add_argument("--samples", type=int, default=15)
    collect.add_argument("--offline", action="store_true")
    display = commands.add_parser("report")
    display.add_argument("baseline", type=Path)
    display.add_argument("candidate", type=Path, nargs="?")
    display.add_argument("--clock", choices=CLOCKS, default="cpu")
    args = parser.parse_args()
    if args.action == "run":
        if not 1 <= args.runs <= 20 or not 1 <= args.samples <= 100:
            parser.error("use 1–20 runs and 1–100 samples")
        run(args)
    else:
        report(args.baseline, args.candidate, args.clock)


if __name__ == "__main__":
    main()
