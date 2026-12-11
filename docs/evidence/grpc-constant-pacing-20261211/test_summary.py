"""Guard the fixed-server comparison against partial, mislabeled and mixed runs."""

import unittest

import summarize


class Comparison(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.docs = summarize.read(summarize.HERE)

    def test_archive(self):
        result = summarize.replay(self.docs)
        self.assertEqual([len(rows) for rows in result.values()], [16, 16, 24])
        for phase, rows in result.items():
            for arm in ("stock", "thread"):
                expected = 36_864 if phase == "trace" else 32_768
                self.assertEqual(sum(r[5] + r[6] for r in rows if r[4] == arm), expected)

    def test_missing_or_replaced_pair(self):
        timing = self.docs["timing"]
        for cells, message in [(timing["cells"][:-1], "incomplete schedule"),
                               (timing["cells"][:1] + timing["cells"][:-1], "schedule slot")]:
            with self.assertRaisesRegex(ValueError, message):
                summarize.replay(dict(self.docs, timing=dict(timing, cells=cells)))

    def test_archive_uses_the_measured_candidate(self):
        with self.assertRaisesRegex(ValueError, "candidate patch changed"):
            summarize.replay(self.docs, dict(summarize.PINS, patch="0" * 64))
        with self.assertRaisesRegex(ValueError, "different phase or build"):
            summarize.replay(self.docs, dict(summarize.PINS, thread=summarize.PINS["stock"]))

    def test_row_controls(self):
        timed = self.docs["timing"]["cells"][0]
        traced = self.docs["trace"]["cells"][0]
        measured = self.docs["cpu"]["cells"][0]
        for reason, row in [
            ("wrong pacer", dict(timed, metrics=dict(timed["metrics"], pacing="thread"))),
            ("missing offers", dict(timed, metrics=dict(timed["metrics"], offered_rpcs=1))),
            ("instrumentation", dict(timed, hook="wire_cpu.so")),
            ("incomplete trace", dict(traced, metrics=dict(traced["metrics"], offer_trace=dict(
                traced["metrics"]["offer_trace"], omitted=1)))),
            ("CPU checkpoints", dict(measured, marks=measured["marks"][:-1])),
        ]:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                summarize.cell(row, row["job"])


if __name__ == "__main__":
    unittest.main()
