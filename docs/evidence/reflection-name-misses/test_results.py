"""Exercise the replay and the lookup allocation regression with recorded batches."""
from copy import deepcopy
import unittest

import results as r


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.old, cls.new, cls.timing = r.load(r.HERE)

    def test_original_and_extended_inputs(self):
        comparisons = list(r.compare(self.old, self.new))
        self.assertEqual(len(comparisons), 49 + 10 + 20)
        self.assertEqual(r.guard(comparisons), [])
        self.assertEqual(len(list(r.rows(self.old, self.new, self.timing))), 476)

    def test_rebuild(self):
        old, new, timing = r.load(r.HERE / "rebuild")
        self.assertEqual(r.guard(r.compare(old, new)), [])
        self.assertEqual(len(list(r.rows(old, new, timing))), 476)
        for first, second in [(self.old, old), (self.new, new)]:
            self.assertEqual(first["inputs"], second["inputs"])
            self.assertEqual(first["costs"], second["costs"])
            for key in r.shared["CASES"]:
                self.assertEqual(first["parses"][key][1:], second["parses"][key][1:])

    def test_out_of_line_fallback_fails_instruction_guard(self):
        data = dict(self.new, costs=r.shared["load"](r.HERE / "out-of-line.json.gz"))
        problems = r.guard(r.compare(self.old, data))
        self.assertEqual(sorted(p[:3] for p in problems), [
            ("collision", "qualified-upper", "instructions"),
            ("collision", "upper", "instructions"),
        ])

    def test_unknown_name_has_no_allocation(self):
        for s in r.SCHEMAS:
            for key in ("missing-name", "missing-number"):
                self.assertEqual(self.new["costs"][s][key][2:], [0, 0])
            self.assertEqual(self.old["costs"][s]["missing-name"][2:], [8192, 90112])
        self.assertTrue(r.guard(r.compare(self.old, self.old)))

    def test_fold_at_most_once(self):
        for name, row in self.new["costs"]["collision"].items():
            self.assertLessEqual(row[2], 4096, name)
        for name in ("missing-empty", "missing-utf8", "short", "missing-qualified"):
            self.assertEqual(self.new["costs"]["collision"][name][2:], [0, 0])

    def test_threshold_applies_to_every_pair(self):
        for metric in range(3):
            old = [100, 100, 100]
            new = old.copy()
            new[metric] += 1
            self.assertEqual(r.guard([("grpc", "proto", old, new)]), [])
            new[metric] += 1
            self.assertTrue(r.guard([("grpc", "proto", old, new)]))
        self.assertTrue(r.guard([("parse", "one.first", [10, 0, 0], [10, 1, 1])]))

    def test_reject_different_key_counts(self):
        other = deepcopy(self.new)
        other["costs"]["channelz"]["json"][0] -= 1
        with self.assertRaises(AssertionError):
            list(r.compare(self.old, other))

    def test_reject_missing_collision_case(self):
        other = deepcopy(self.new)
        del other["costs"]["collision"]["collision"]
        with self.assertRaises(AssertionError):
            list(r.compare(self.old, other))

    def test_reject_mismatched_cpu(self):
        data = deepcopy(self.timing)
        data["trials"][1]["cpus"] = data["trials"][0]["cpus"]
        with self.assertRaises(AssertionError):
            list(r.rows(self.old, self.new, data))

    def test_reject_mismatched_parse_denominator(self):
        data = deepcopy(self.timing)
        data["trials"][0]["blocks"][0]["parses"]["4"]["after"]["words.8"][0] = 65536
        with self.assertRaises(AssertionError):
            list(r.rows(self.old, self.new, data))


if __name__ == "__main__":
    unittest.main()
