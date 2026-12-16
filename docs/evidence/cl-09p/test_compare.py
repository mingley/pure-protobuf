"""CL-09p replay checks. No timing or Rust build required."""
import gzip
import json
import unittest

import compare as probe


class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = probe.HERE / "raw.json.gz"
        cls.meta, cls.rows = json.loads(gzip.decompress(path.read_bytes()))

    def test_saved(self):
        windows = probe.validate(self.meta, self.rows)
        self.assertEqual(len(windows), 9)
        self.assertEqual(sum(a.count(-1) for _, _, a, _ in windows.values()), 45)
        _, submitted, admitted, warm_rejects = windows[2, "queue"]
        self.assertEqual(warm_rejects, 0)
        self.assertEqual(probe.longest_gap(submitted, admitted), (26_524_452, 109, 45))
        self.assertEqual(probe.stats(submitted, admitted, 166_236)[1], [45, 140, 5983, 6073, 28, 186])

    def test_order_and_integrity(self):
        roles = [r for _, r in probe.order()]
        for i in range(3):
            self.assertCountEqual(roles[i::3], ["base", "repeat", "queue"])
        first, *rest = self.rows
        for bad in [self.rows[:-1], self.rows[::-1], [first, first, *rest[1:]],
                    [dict(first, data=first["data"] + "\n"), *rest],
                    [dict(first, before=first["after"] + 1), *rest]]:
            with self.assertRaises(ValueError):
                probe.validate(self.meta, bad)

    def test_identity_and_topology(self):
        for change in [dict(binaries={"base": "0" * 64, "queue": "0" * 64}),
                       dict(workload={}), dict(sources={}), dict(siblings=["0-4", "0-4"]),
                       dict(receiver=self.meta["sender"])]:
            with self.assertRaises(ValueError):
                probe.validate(dict(self.meta, **change), self.rows)

    def test_rejections(self):
        # One warmup and one measured rejection. Never invent an admission.
        data = ("100 40 50 2\n0 1 -1\n" + "0 1 2\n" * (probe.WARM - 1) +
                "0 1 -1\n" + "0 1 2\n" * (probe.N - 1))
        _, submitted, admitted, warm_rejects = probe.parse(data, "queue")
        self.assertEqual((warm_rejects, admitted.count(-1)), (1, 1))
        self.assertEqual(probe.stats(submitted, admitted, 19)[0], [1, 1, None, None, None])
        for bad in [data.replace("50 2", "50 1"), data.replace("-1", "-2")]:
            with self.assertRaises(ValueError):
                probe.parse(bad, "queue")
        with self.assertRaises(ValueError):
            probe.parse(data.replace("50 2", "50"), "base")

    def test_timestamps_and_counts(self):
        tail = "1 2 3\n" * (probe.N + probe.WARM - 1)
        for row in ["", "1 2 1\n", "80003 2 3\n", "0 -1 2\n", "1 2 300000\n", "1 2\n"]:
            with self.assertRaises(ValueError):
                probe.parse("100 40 50\n" + row + tail, "base")
        with self.assertRaises(ValueError):
            probe.parse("100 60 50\n1 2 3\n" + tail, "repeat")

    def test_budget_boundary(self):
        # A budget of 10.9 ns admits 10 ns, but not 11 ns.
        submit = [0, 11, probe.STEP] + [0] * (probe.N - 3)
        admit = [11, 11, probe.STEP] + [10] * (probe.N - 3)
        self.assertEqual(probe.stats(submit, admit, 109)[1], [0, 2, 1, 3, 1, 1])


if __name__ == "__main__":
    unittest.main()
