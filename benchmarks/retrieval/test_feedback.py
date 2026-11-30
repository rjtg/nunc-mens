import unittest

from benchmarks.retrieval.feedback import evaluate


def run(key, mode, judgment, case="a", revision="r"):
    return {
        "query_id": key, "mode": mode, "index_digest": "digest",
        "parameters": {"case": case, "category": "concurrency"},
        "results": [{"chunk_id": "chunk", "revision": revision, "rank": 2}],
        "judgments": {"chunk": judgment} if judgment else {},
    }


class FeedbackTest(unittest.TestCase):
    def test_pool_reuses_explicit_judgments_for_a_case_and_revision(self):
        runs = [run("a", "semantic", "relevant"), run("b", "keyword", None),
                run("c", "hybrid", None, revision="new"), run("d", "semantic", None, case=None)]
        report = evaluate({"version": 1, "runs": runs})
        by_mode = {row["mode"]: row for row in report["all_runs"]}
        self.assertEqual(by_mode["keyword"]["observed_mrr"], .5)
        self.assertEqual(by_mode["hybrid"]["unjudged_runs"], 1)
        self.assertEqual(by_mode["semantic"]["unjudged_runs"], 1)
        self.assertEqual(len(report["paired_cases"]), 3)

    def test_conflicting_labels_are_unknown(self):
        runs = [run("a", "semantic", "relevant"), run("b", "keyword", "not-relevant")]
        for row in evaluate({"version": 1, "runs": runs})["all_runs"]:
            self.assertEqual(row["conflicting"], 1)
            self.assertIsNone(row["precision_among_judged"])

    def test_corrupt_label_is_rejected(self):
        row = run("a", "semantic", None)
        row["judgments"] = {"unknown": "relevant"}
        with self.assertRaisesRegex(ValueError, "absent"):
            evaluate({"version": 1, "runs": [row]})


if __name__ == "__main__":
    unittest.main()
