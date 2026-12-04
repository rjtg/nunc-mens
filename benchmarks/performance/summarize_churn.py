"""Summarize watcher churn and explicit publication measurements."""

import argparse
import gzip
import json
from pathlib import Path
import re
from statistics import median

from benchmarks.performance.summarize import tail


def trials(path):
    reader = gzip.open if path.suffix == ".gz" else open
    with reader(path, "rt", encoding="utf-8") as file:
        metadata = {}
        for line in file:
            row = json.loads(line)
            if row["record"] == "metadata":
                metadata = row
            elif row["record"] == "watcher":
                yield metadata, row


def report(meta, row):
    polls = row["polls"]
    query_ms = [query["seconds"] * 1000 for query in polls]
    request_profiles = row.get("stages_ns_in_service_order")
    if request_profiles is None:
        request_profiles = [query["stages_ns"] for query in polls]
    else:
        request_profiles = request_profiles[1:]
    commits = [
        profile for profile in row["sync_profiles"]
        if "sync_commit" in profile["stages_ns"]
    ]
    embedded = sum(
        int(re.search(r"\((\d+) embedded,", line)[1])
        for line in row["publication_reports"]
    )
    if row.get("manual"):
        embedded = row["manual"]["report"]["embedded"]
    final = str(max(map(int, row["edit_ns_by_generation"])))
    overlapping = sum(
        any(query["started_ns"] <= pub["started_ns"] + pub["stages_ns"]["cli"]
            and query["finished_ns"] >= pub["started_ns"] for pub in commits)
        for query in polls
    )
    def writer_ms(name):
        return sum(pub["stages_ns"].get(name, 0) for pub in commits) / 1e6

    def max_reader_ms(name):
        return max((request.get(name, 0) for request in request_profiles), default=0) / 1e6

    return (
        meta["requested_chunks"], meta.get("transport", "resident"),
        row.get("pattern", meta.get("pattern")), row.get("tuning", "immediate" if meta.get("immediate") else "default"),
        len(polls), f"{median(query_ms):.2f}", f"{tail(query_ms, .95):.2f}", f"{tail(query_ms, .99):.2f}",
        f"{row['latency_seconds_by_observed_generation'][final]:.2f}", len(commits), embedded, overlapping,
        f"{writer_ms('cli'):.1f}", f"{writer_ms('sync_embedding'):.1f}",
        f"{writer_ms('ledger_lock_wait'):.2f}", f"{writer_ms('index_lock_wait'):.2f}",
        f"{writer_ms('ledger_lock_hold'):.2f}", f"{writer_ms('index_lock_hold'):.2f}",
        f"{max_reader_ms('ledger_lock_wait'):.2f}", f"{max_reader_ms('index_lock_wait'):.2f}",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    header = (
        "Chunks", "Transport", "Pattern", "Tuning", "Queries", "p50 ms", "p95 ms", "p99 ms",
        "Final lag s", "Commits", "Embedded", "Overlapping queries", "Sync ms", "Embedding ms",
        "Publisher ledger wait ms", "Publisher index wait ms", "Publisher ledger hold ms", "Publisher index hold ms",
        "Max reader ledger wait ms", "Max reader index wait ms",
    )
    print("| " + " | ".join(header) + " |")
    print("| " + " | ".join("---" for _ in header) + " |")
    for path in args.files:
        for meta, row in trials(path):
            print("| " + " | ".join(map(str, report(meta, row))) + " |")


if __name__ == "__main__":
    main()
