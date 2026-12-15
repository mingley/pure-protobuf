"""Check the archived measurements and make sure invalid comparisons fail closed."""
from copy import deepcopy
import json
from statistics import median
import unittest

import results as r


class Evidence(unittest.TestCase):
    def setUp(self):
        self.data = r.load(r.HERE / "data.json.gz")

    def test_runs_and_pre_edit_controls(self):
        previous = r.load(r.ROOT / "data.json.gz")
        baseline = r.load(r.HERE / "baseline.json.gz")
        for data in (self.data, r.load(r.HERE / "repeat.json.gz")):
            r.check(data)
            for t in data["trials"]:
                for kind in ("reads", "lookup"):
                    for name, row in previous["trials"][0][kind]["after"].items():
                        self.assertEqual(row[1:], baseline[kind][name][1:])
                    self.assertEqual(baseline[kind], t[kind]["before"])
        proof = json.loads((r.HERE / "conformance.json").read_text())
        self.assertEqual(proof["git_commit"], r.SOURCES[1])
        self.assertTrue(proof["overall_passed"])
        self.assertFalse(proof["dirty_source"])

    def test_read_savings_and_counter_guard(self):
        for key in ("one", "many", "skip-bool-first", "skip-array-last", "ignore-16-desc"):
            data = deepcopy(self.data)
            for trial in data["trials"]:
                trial["reads"]["after"][key] = trial["reads"]["before"][key]
            with self.assertRaises(AssertionError):
                r.check(data)
        self.data["trials"][1]["reads"]["after"]["parse.empty"][0] *= 1.02
        with self.assertRaises(AssertionError):
            r.check(self.data)

    def test_map_loop_comparison(self):
        for name in ("data", "repeat"):
            trial = r.load(r.HERE / "trial" / (name + ".json.gz"))
            r.check(trial, trial=True)
            with self.assertRaises(AssertionError):
                r.check(trial)
        loop = r.load(r.HERE / "trial" / "loop.json.gz")
        self.assertEqual(loop["hashes"]["cases.txt"], self.data["inputs"]["cases.txt"])
        self.assertEqual(loop["hashes"]["after/clocked"], trial["binaries"]["after/clocked"])
        self.assertEqual(loop["hashes"]["before/clocked"], self.data["binaries"]["before/clocked"])
        self.assertEqual(loop["hashes"]["fourth/clocked"], self.data["binaries"]["after/clocked"])

        self.assertEqual([t["cpu"] for t in loop["trials"]], ["4", "3"])
        for placement in loop["trials"]:
            blocks = placement["blocks"]
            self.assertEqual(len(blocks), 4)
            names = [k for k in blocks[0]["after"] if k.startswith("parse.")]
            self.assertEqual(len(names), 28)
            wins = 0
            for key in names:
                original, revised = (median(b[a][key][-2] for b in blocks)
                                     for a in ("after", "fourth"))
                wins += revised < original * 0.99
            self.assertEqual(wins, 20)

    def test_intermediate_designs(self):
        base = self.data["trials"][0]["reads"]["before"]
        trials = r.load(r.HERE / "trials.json.gz")
        first = trials["first"]["reads"]
        misses = {k for k in r.targets(base)
                  if all(first[k][i] * 100 > base[k][i] * 98 for i in (0, 1))}
        self.assertEqual(misses, {f"skip-{v}-{p}" for v in ("null", "bool", "big")
                                  for p in ("first", "last")})
        second = trials["second"]["reads"]
        self.assertGreater(second["empty"][0] / base["empty"][0], 1.01)

    def test_reject_non_comparable_peer_rows(self):
        for name in ("conflict", "upper-ignore", "reject-one"):
            data = deepcopy(self.data)
            peer = data["trials"][0]["reads"]["peer"]
            peer[name] = peer["json"]
            with self.assertRaises(AssertionError):
                r.check(data)


if __name__ == "__main__":
    unittest.main()
