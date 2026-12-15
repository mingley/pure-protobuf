"""Verify the replay, coverage and boundaries of the counter guard."""
from copy import deepcopy
import json
import unittest

import results as r


class EntryResults(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.first, cls.repeat = (r.load(r.HERE / (name + ".json.gz")) for name in ("data", "repeat"))

    def test_rebuild(self):
        self.assertEqual(self.first["inputs"], self.repeat["inputs"])
        for data in (self.first, self.repeat):
            r.check(data)
            for t in data["trials"]:
                self.assertEqual(list(r.guard(t)), [])
                for kind, n in (("reads", 80), ("lookup", 7)):
                    self.assertEqual(len(t[kind]["after"]), n)
                    for key, before in t[kind]["before"].items():
                        after = t[kind]["after"][key]
                        saved = (before[1] - after[1], before[2] - after[2])
                        if key in ("conflict", "backwards"):
                            self.assertEqual(saved, (1, 42))
                        elif key.startswith("FieldNameDuplicateDifferentCasing"):
                            self.assertEqual(saved, (2, 126))
                        elif key in ("FieldNameDuplicate", "parse.FieldNameDuplicate"):
                            self.assertEqual(saved, (1, 130))
                        elif key.startswith("reject-"):
                            self.assertEqual(saved, (1, 38))
                        else:
                            self.assertEqual(saved, (0, 0))
        proof = json.loads((r.HERE / "conformance.json").read_text())
        self.assertTrue(proof["overall_passed"])
        self.assertFalse(proof["dirty_source"])
        self.assertEqual(proof["git_commit"], r.SOURCES[1])

    def test_order_controls(self):
        lines = (r.HERE / "controls.txt").read_text().splitlines()
        self.assertEqual(len(lines), 12)
        for forward, back in zip(lines[::2], lines[1::2], strict=True):
            name, *meta, first = forward.split(" ", 5)
            other, *fields, last = back.split(" ", 5)
            self.assertEqual(name.replace("-asc", "-desc"), other)
            self.assertEqual(meta, fields)
            a, b = json.loads(first), json.loads(last)
            self.assertEqual(len(a), int(name.split("-")[1]))
            self.assertEqual(a, b)
            self.assertEqual(list(a), sorted(a))
            self.assertEqual(list(a), list(reversed(b)))

    def test_guard_detects_losses_and_missed_targets(self):
        for key, metric, label in [("parse.many", 0, "instructions"),
                                   ("upper", 1, "requests"), ("zero", 2, "bytes")]:
            t = deepcopy(self.first["trials"][0])
            t["reads"]["after"][key][metric] *= 2
            self.assertIn(("reads", key, label, "regression"), list(r.guard(t)))
        t = deepcopy(self.first["trials"][0])
        t["reads"]["after"]["known-8-desc"] = t["reads"]["before"]["known-8-desc"]
        self.assertIn(("reads", "known-8-desc", "instructions", "below target"), list(r.guard(t)))

    def test_excludes_rejected_or_mismatched_outputs(self):
        for key in ("reject-many", "conflict", "upper-ignore"):
            data = deepcopy(self.first)
            peer = data["trials"][0]["reads"]["peer"]
            peer[key] = peer["one"]
            with self.assertRaises(AssertionError):
                r.check(data)


if __name__ == "__main__":
    unittest.main()
