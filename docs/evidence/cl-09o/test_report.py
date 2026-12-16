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

    def test_identical_window_under_a_different_label(self):
        rows = copy.deepcopy(self.rows)
        for k in ("data", "sha256"):
            rows[1][k] = rows[0][k]
        with self.assertRaises(ValueError):
            report.validate(self.meta, rows)

    def test_cpu_groups(self):
        meta = dict(sender=1, receiver=2, siblings=["0-1", "2,4"], cpuset="0-4")
        probe.topology(meta)
        for bad in (dict(siblings=["0-2", "1-2"]), dict(cpuset="0-1")):
            with self.assertRaises(ValueError):
                probe.topology(dict(meta, **bad))

    def test_first_crossing(self):
        # Integer ns receive times of 10 pass 10.9, while 11 fails.
        self.assertEqual(report.classify(5, [16, 15, 6, 5], [11, 11, 2, 0],
                                        [22, 12, 13, 10], 109), (1, 1, 1, 3, 2))

    def test_conditions(self):
        for bad in [dict(sender=self.meta["receiver"]), dict(step_ns=1), dict(measured=9999),
                    dict(seed=-1), dict(source="invalid"), dict(guard_ns=0),
                    dict(modes={}), dict(siblings=["0", "0"])]:
            with self.assertRaises(ValueError):
                report.validate(dict(self.meta, **bad), self.rows)

    def test_raw_constraints(self):
        head = b"100 45 50\n"
        tail = b"1 2 3\n" * (probe.N + probe.WARM - 1)
        for malformed in [b"", b"1 3 2\n", b"3 2 4\n", b"-1 1 1\n", b"1 5 500000\n",
                          b"2 3\n", b"500000 500000 500000\n"]:
            with self.assertRaises(ValueError):
                probe.parse(head + malformed + tail)

    def test_guard(self):
        head = b"100 45 50\n"
        row = b"80000 0 10\n"
        n = probe.N + probe.WARM
        with self.assertRaises(ValueError):
            probe.parse(head + row*n)
        self.assertEqual(len(probe.parse(head + row*n, 80_000)[3]), probe.N)
        with self.assertRaises(ValueError):
            probe.parse(head + b"80001 0 10\n" + row*(n-1), 80_000)


if __name__ == "__main__":
    unittest.main()
