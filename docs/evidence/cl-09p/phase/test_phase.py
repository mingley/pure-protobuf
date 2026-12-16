"""Offline checks for the CL-09p absolute phase screen."""
import gzip
import json
import unittest
from unittest.mock import patch

import phase


class Phase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = gzip.decompress((phase.DIR / "raw.jsonl.gz").read_bytes())
        cls.meta, *cls.rows = map(json.loads, cls.raw.splitlines())

    def test_replay(self):
        _, windows, throttles, budget = phase.replay(self.raw)
        self.assertEqual((len(windows), throttles), (12, 0))
        self.assertEqual(sum(w["counts"][-1] for w in windows.values()), 2793)
        for (offset, _), w in windows.items():
            self.assertTrue(all(10 * n > budget for n in w["p99"][1:]))
            for h in w["halves"]:
                peak = 625_000 if offset % phase.STEP else 0
                self.assertTrue(all(h[peak] > h[p] for p in h if p != peak))

    def test_capture_commands(self):
        # Replay the saved child outputs. No fresh timing.
        def child(cmd, timeout):
            row = next(records)
            name = "queue" if row["role"] == "queue" else "base"
            self.assertEqual(cmd, [phase.DIR / name, "guard", "0", "4", str(row["phase"])])
            return row["data"].encode()
        records = iter(self.rows)
        ticks = [r[k] for r in self.rows for k in ("before", "after")]
        with patch.object(phase.subprocess, "check_output", child), patch.object(
                phase, "throttled", side_effect=ticks):
            self.assertEqual(list(phase.collect(phase.DIR, 0, 4)), self.rows)

    def test_phases_and_stamps(self):
        row = self.rows[0]
        first, rest = row["data"].split("\n", 1)
        for i in range(3):
            parts = first.split()
            parts[i] = str(int(parts[i]) + 1)
            with self.assertRaises(ValueError):
                phase.window(dict(row, data=" ".join(parts) + "\n" + rest), 166_236)

    def test_missing_or_reordered(self):
        for bad in [self.rows[1:], self.rows[::-1], self.rows + self.rows[:1],
                    [dict(self.rows[0], data=""), *self.rows[1:]]]:
            with self.assertRaises(ValueError):
                phase.replay(b"\n".join(json.dumps(r).encode() for r in [self.meta, *bad]))

    def test_queue_full(self):
        row = next(r for r in self.rows if r["role"] == "queue")
        lines = row["data"].splitlines()
        for i in (2, 2 + phase.WARM):
            lines[i] = lines[i].rsplit(" ", 1)[0] + " -1"
        with self.assertRaisesRegex(ValueError, "rejection"):
            phase.window(dict(row, data="\n".join(lines)), 166_236)
        lines[1] = lines[1].rsplit(" ", 1)[0] + " 2"
        w = phase.window(dict(row, data="\n".join(lines)), 166_236)
        self.assertEqual((w["warm_rejected"], w["late"][0], w["p99"][2]), (1, 1, None))
        self.assertEqual(w["counts"], phase.window(row, 166_236)["counts"])


if __name__ == "__main__":
    unittest.main()
