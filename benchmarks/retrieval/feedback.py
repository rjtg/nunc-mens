"""Report offline quality and judgment coverage from a nunc feedback export."""

import argparse
from collections import defaultdict
import json
from pathlib import Path


def evaluate(dataset):
    if dataset.get("version") != 1 or not isinstance(dataset.get("runs"), list):
        raise ValueError("expected a version 1 nunc feedback export")
    runs = dataset["runs"]
    ids = {run["query_id"] for run in runs}
    if len(ids) != len(runs):
        raise ValueError("duplicate feedback query ID")
    votes = defaultdict(lambda: defaultdict(set))
    modes = defaultdict(set)
    cases = {}
    for run in runs:
        params = run["parameters"]
        case = params["case"]
        key = (params["category"], case, run["index_digest"]) if case else (run["query_id"],)
        cases[run["query_id"]] = key
        modes[key].add(run["mode"])
        remaining = dict(run["judgments"])
        for hit in run["results"]:
            grade = remaining.pop(hit["chunk_id"], None)
            if grade is not None:
                if grade not in ("relevant", "not-relevant"):
                    raise ValueError("invalid judgment")
                votes[key][(hit["chunk_id"], hit["revision"])].add(grade)
        if remaining:
            raise ValueError("judgment refers to a result absent from its run")

    all_rows = defaultdict(list)
    paired_rows = defaultdict(list)
    for run in runs:
        key = cases[run["query_id"]]
        matches = votes[key]
        ranked = sorted(run["results"], key=lambda hit: hit["rank"])
        judgments = [matches.get((hit["chunk_id"], hit["revision"]), set()) for hit in ranked]
        judged = sum(len(value) == 1 for value in judgments)
        positive = sum(value == {"relevant"} for value in judgments)
        first = next((hit["rank"] for hit, value in zip(ranked, judgments)
                      if value == {"relevant"}), None)
        counts = (len(ranked), judged, positive, sum(len(g) > 1 for g in judgments), first)
        group = (run["mode"], run["parameters"]["category"])
        all_rows[group].append(counts)
        if len(key) == 3 and len(modes[key]) > 1:
            paired_rows[group].append(counts)

    def summarize(groups):
        rows = []
        for (mode, category), group in sorted(groups.items()):
            returned, judged, relevant, conflicts = [sum(row[n] for row in group) for n in range(4)]
            with_judgments = [row for row in group if row[1]]
            rows.append({
                "mode": mode,
                "category": category,
                "runs": len(group),
                "unjudged_runs": len(group) - len(with_judgments),
                "judged_runs_without_a_known_relevant_hit": sum(not row[2] for row in with_judgments),
                "returned": returned,
                "judged": judged,
                "conflicting": conflicts,
                "judgment_coverage": judged / returned if returned else None,
                "precision_among_judged": relevant / judged if judged else None,
                "observed_mrr": (sum(1 / row[4] for row in with_judgments if row[4])
                                 / len(with_judgments) if with_judgments else None),
            })
        return rows

    return {"all_runs": summarize(all_rows), "paired_cases": summarize(paired_rows)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("export", type=Path)
    args = parser.parse_args()
    print(json.dumps(evaluate(json.loads(args.export.read_text(encoding="utf-8"))), indent=2))


if __name__ == "__main__":
    main()
