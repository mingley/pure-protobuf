"""Check the archived measurements and make sure invalid comparisons fail closed."""
from copy import deepcopy
import json
import unittest

import results as r


class Evidence(unittest.TestCase):
    def setUp(self):
        self.data = r.load(r.HERE / "data.json.gz")

    def test_runs_and_pre_edit_controls(self):
        previous = r.load(r.SEEN / "data.json.gz")
        baseline = r.load(r.HERE / "baseline.json.gz")
        for data in (self.data, r.load(r.HERE / "repeat.json.gz")):
            r.check(data)
            for t in data["trials"]:
                for kind in ("reads", "lookup"):
                    for name, row in previous["trials"][0][kind]["after"].items():
                        self.assertEqual(row, baseline[kind][name])
                    self.assertEqual(baseline[kind], t[kind]["before"])
        proof = json.loads((r.HERE / "conformance.json").read_text())
        self.assertEqual(proof["git_commit"], r.SOURCES[1])
        self.assertTrue(proof["overall_passed"])
        self.assertFalse(proof["dirty_source"])

    def test_read_savings_and_counter_guard(self):
        for key in ("json", "null", "nested", "many", "wide", "known-16-asc", "ignore-16-desc"):
            data = deepcopy(self.data)
            for trial in data["trials"]:
                trial["reads"]["after"][key] = trial["reads"]["before"][key]
            with self.assertRaises(AssertionError):
                r.check(data)
        self.data["trials"][1]["reads"]["after"]["parse.empty"][0] *= 1.02
        with self.assertRaises(AssertionError):
            r.check(self.data)

    def test_discarded_designs_exceeded_the_limit(self):
        baseline = self.data["trials"][0]["reads"]["before"]
        trials = r.load(r.HERE / "trials.json.gz")
        self.assertEqual(len(trials), 5)
        for name, trial in trials.items():
            reads = trial["reads"]
            self.assertEqual(reads.keys(), baseline.keys())
            self.assertTrue(any(row[0] * 100 > baseline[k][0] * 101
                                for k, row in reads.items()), name)

    def test_reject_non_comparable_peer_rows(self):
        for name in ("conflict", "upper-ignore", "reject-one"):
            data = deepcopy(self.data)
            peer = data["trials"][0]["reads"]["peer"]
            peer[name] = peer["json"]
            with self.assertRaises(AssertionError):
                r.check(data)


if __name__ == "__main__":
    unittest.main()
