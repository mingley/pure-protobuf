"""Run from the repository root. Reject trace identity and timing mistakes."""
import json
import lzma
from pathlib import Path
import unittest

from check import validate


class AdmissionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = []
        for name in ("events.json.xz", "reverse.json.xz"):
            with lzma.open(Path(__file__).with_name(name), "rt") as f:
                cls.data.append(json.load(f))

    def test_policy_order_and_builds(self):
        a, b = self.data
        self.assertEqual(a["hashes"], b["hashes"])
        self.assertEqual(a["cpus"], b["cpus"])
        for left, right in zip(a["rows"], b["rows"], strict=True):
            self.assertEqual(left["job"], right["job"])
            self.assertNotEqual(left["mode"], right["mode"])
        for d in self.data:
            counts, samples = validate(d)
            for k, c in counts.items():
                self.assertEqual(c["calls"], len(samples[k]))
                self.assertEqual(c["exhausted"], c["no_budget"])

    def test_invalid_mode(self):
        d = self.data[0]
        with self.assertRaisesRegex(ValueError, "mode order"):
            validate({**d, "reverse": True})

    def test_depleted_admission_must_yield(self):
        d = self.data[1]
        row = d["rows"][0]
        self.assertEqual(row["mode"], "yield")
        streams = list(row["raw"]["streams"])
        # Choose a child that still had budget at its first poll in the
        # admission turn. Simulate a depleted admission without the yield.
        i = next(i for i, s in enumerate(streams) if s[35] == s[36] == 2)
        streams[i] = list(streams[i])
        streams[i][35:37] = [1, 1]
        bad = dict(row, raw=dict(row["raw"], streams=streams))
        with self.assertRaisesRegex(ValueError, "failed to yield"):
            validate(dict(d, rows=[bad, *d["rows"][1:]]))


if __name__ == "__main__":
    unittest.main()
