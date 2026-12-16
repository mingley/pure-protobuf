"""Offline negative controls for saved windows and malformed input."""
import copy
import unittest

import probe
import report


class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.meta, cls.rows = report.read(report.HERE / "raw.json.gz")

    def test_saved(self):
        self.assertEqual(len(report.validate(self.meta, self.rows)), 9)

    def test_order(self):
        roles = [role for _, role in probe.schedule()]
        for position in range(3):
            self.assertCountEqual(roles[position::3], probe.MODES.keys())
        self.assertEqual(probe.MODES["base"], probe.MODES["repeat"])

    def test_missing_reordered_or_altered(self):
        changed = copy.deepcopy(self.rows)
        changed[0]["data"] += "1 1\n"
        for rows in [self.rows[:-1], self.rows[::-1], self.rows + self.rows[:1], changed]:
            with self.assertRaises(ValueError):
                report.validate(self.meta, rows)

    def test_conditions(self):
        for bad in [dict(sender=self.meta["receiver"]), dict(step_ns=1), dict(measured=9999),
                    dict(seed=-1), dict(source="invalid")]:
            with self.assertRaises(ValueError):
                report.validate(dict(self.meta, **bad), self.rows)

    def test_raw_constraints(self):
        head = b"100 45 50\n"
        tail = b"2 3\n" * (probe.N + probe.WARM - 1)
        for malformed in [b"", b"3 2\n", b"-1 1\n", b"1 500000\n", b"2 3 4\n"]:
            with self.assertRaises(ValueError):
                probe.parse(head + malformed + tail)


if __name__ == "__main__":
    unittest.main()
