"""Offline checks for both sides of the profiled four-reply RPC."""
import gzip
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import scheduler as s


class Profiles(unittest.TestCase):
    def test_worker_is_not_a_second_charge(self):
        worker = "multi_thread6worker"
        rows = [["launch", "task3raw4pollBlockingTask", 1, 100],
                [worker, "task3raw4pollstreaming_output_call", 4, 70],
                ["io", "task5waker11wake_by_val", 2, 15]]
        data = dict(total=100, edges=rows)
        counts = s.summarize(data, 100)
        self.assertEqual((counts["polls"], counts["wakes"], counts["outside"]), (4, 2, 30))
        rows.append(rows[1])
        with self.assertRaisesRegex(ValueError, "double-counted"):
            s.summarize(data, 100)

    def test_partial_or_inconsistent_profile(self):
        with TemporaryDirectory() as wd:
            path = Path(wd) / "input"
            header = "events: Ir\npositions: line\nsummary: 100\ntotals: 100\n"
            for bad in ("fn=caller\n0 99\n", "fn=caller\n0 100\ncfn=task3raw4poll\ncalls=1 0\n"):
                path.write_text(header + bad)
                with self.assertRaises(ValueError):
                    s.graph(path, 100)

    def test_evidence_and_missing_peer(self):
        path = s.HERE / "scheduler.json.gz"
        rows = s.read(path)
        self.assertEqual(len(rows), 32)
        for (block, peer, side, count), row in rows.items():
            if side == "server":
                self.assertEqual(row["producer_polls"], count)
        data = json.loads(gzip.decompress(path.read_bytes()))
        data["samples"].pop()
        with TemporaryDirectory() as wd:
            partial = Path(wd) / path.name
            partial.write_bytes(gzip.compress(json.dumps(data).encode()))
            with self.assertRaises(ValueError):
                s.read(partial)


if __name__ == "__main__":
    unittest.main()
