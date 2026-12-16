"""Exercise malformed and incomplete CL-09m captures without starting an RPC."""
import contextlib
import io
import json
from pathlib import Path
import unittest
from unittest.mock import patch

import pilot
import report

HERE = Path(__file__).resolve().parent


class Replay(unittest.TestCase):
    def test_balance(self):
        for blocks in (3, 6):
            schedule = list(pilot.schedule(blocks))
            for op, cap, period in pilot.CELLS:
                roles = [r["role"] for r in schedule
                         if (r["op"], r["cap_us"], r["offer_us"]) == (op, cap, period)]
                for slot in range(3):
                    self.assertCountEqual(roles[slot::3], pilot.ROLES * (blocks // 3))

    def test_reject_invalid_window(self):
        row = json.loads((HERE / "rows.jsonl").read_text().splitlines()[0])
        n = row["ok"]
        pilot.validate(row, n)
        for key, value in (("calls", n), ("ok", n-1), ("errors", 1), ("p99_ns", 0),
                           ("cpu_ns", 0), ("rss_kib", 0), ("allocs", 1), ("late", n+1)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                pilot.validate(dict(row, **{key: value}), n)

    def test_incomplete_or_reordered(self):
        text = (HERE / "rows.jsonl").read_text().splitlines()
        for rows in (text[:-1], text+text[-1:], text[1:]+text[:1]):
            with patch.object(Path, "read_text", return_value="\n".join(rows)):
                with self.assertRaises(ValueError):
                    report.read(HERE / "rows.jsonl", pilot.schedule(3))

    def test_failed_capture(self):
        with patch.object(Path, "exists", return_value=True):
            with self.assertRaisesRegex(ValueError, "failed capture"):
                report.timing(HERE)

    def test_invalid_stack(self):
        lines = (HERE / "stack.jsonl").read_text().splitlines()
        first = dict(json.loads(lines[0]), stack_bytes=[])
        with patch.object(Path, "read_text", return_value="\n".join([json.dumps(first), *lines[1:]])):
            with self.assertRaisesRegex(ValueError, "stack samples"):
                report.stacks(HERE / "stack.jsonl")

    def test_saved(self):
        with contextlib.redirect_stdout(io.StringIO()):
            report.timing(HERE)
            report.stacks(HERE / "stack.jsonl")


if __name__ == "__main__":
    unittest.main()
