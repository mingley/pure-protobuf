"""Reject stale builds, wrong policy order and impossible slot histories."""
import gzip
import json
import lzma
from pathlib import Path
import unittest

from check import slot, validate

HERE = Path(__file__).parent


class SlotTests(unittest.TestCase):
    def test_trace_identity(self):
        with gzip.open(HERE / "pairs-1.json.gz", "rt") as f:
            paired = json.load(f)
        hashes = None
        for reverse, name in enumerate(("events", "reverse")):
            with self.subTest(name=name), lzma.open(HERE / f"{name}.json.xz", "rt") as f:
                data = json.load(f)
                self.assertIs(data["reverse"], bool(reverse))
                self.assertEqual(data["hashes"][0], paired["sha256"]["base"])
                self.assertEqual(data["cpus"], paired["cpus"])
                if hashes is not None:
                    self.assertEqual(data["hashes"], hashes)
                hashes = data["hashes"]
                counts, times = validate(data)
                self.assertGreater(counts["slots8", "yield"]["parked"], 0)
                for k, c in counts.items():
                    self.assertEqual(c["exhausted"], c["no_budget"])
                    self.assertEqual(c["calls"], len(times[k]))
                with self.assertRaisesRegex(ValueError, "policy order"):
                    validate(dict(data, reverse=not reverse))

    def test_slot_guards(self):
        s = [0] * 41
        s[3:5], s[14] = (2, 3), 10
        s[35:] = (2, 1, 2, 2, 4, 9)
        polls = [[0] * 17 for _ in range(2)]
        polls[0][13:16], polls[1][14:16] = (4, 1, 6), (8, 11)

        def inspect(stream, occupied):
            return slot(stream, "yield", polls, [1, 8], occupied)

        seen = set()
        self.assertEqual(inspect(s, seen), (0, True, "batch"))
        with self.assertRaisesRegex(ValueError, "two slots"):
            inspect(s, seen)
        for i, value in ((35, 1), (36, 2), (38, 1), (39, 0), (40, 0), (40, 5)):
            bad = s.copy()
            bad[i] = value
            with self.subTest(i=i, value=value), self.assertRaises(ValueError):
                inspect(bad, set())


if __name__ == "__main__":
    unittest.main()
