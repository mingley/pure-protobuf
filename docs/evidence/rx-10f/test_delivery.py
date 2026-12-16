"""Check frame boundaries without running either server."""
import io
from pathlib import Path
from runpy import run_path
import struct
import unittest

HERE = Path(__file__).resolve().parent
report = run_path(str(HERE / "report.py"))
parse = report["capture"]["parse"]


def events(length=518, flags=5, count=2):
    # Input ends at 100. Headers and a partial message finish at 120.
    # The last 518 bytes of the first response arrive in the next write.
    frames = [
        (90, 119, 1, 1, 4, 0, 1), (100, 1055, 2, 0, 1, 0, 1),
        (120, 47, 1, 1, 4, 1, 2), (120, 517, 1, 0, 0, 1, 2),
        (150, length, 2, 0, 0, 1, 1), (270, 3105, 3, 0, 0, 1, 1),
        (270, 12, 3, 1, flags, 1, 1),
    ]
    header = struct.pack("<4I", count * len(frames), 1, 2, 3)
    return io.BytesIO(header + b"".join(
        struct.pack("<QIIIBBBB", ns, sid, *fields)
        for ns, *fields in frames for sid in range(1, count * 2, 2)
    ))


class Check(unittest.TestCase):
    def test_first_reply_crosses_writes(self):
        traces = parse(events(), 2)
        self.assertEqual(traces["calls"], [[20, 30, 1, 1, 1, 3]] * 2)
        report["audit_excerpt"](traces)
        traces["calls"][0][1] += 1
        with self.assertRaises(ValueError):
            report["audit_excerpt"](traces)

    def test_rejects_missing_calls_bytes_and_trailers(self):
        for trace in (events(count=1), events(length=517), events(flags=4)):
            with self.assertRaises(ValueError):
                parse(trace, 2)


if __name__ == "__main__":
    unittest.main()
