"""Offline RX-10p checks. No binaries, network, timers or launch required."""
from io import BytesIO
import unittest

from overlap import OLDER, WRITE, extract, siblings, union, validate
from requests_trace import intervals, read_writes, run, summarize, wire
from test_summarize import fixture


def writes():
    # The first syscall stops midway through the request header. The last
    # one returns a timestamp after the server has already recorded DATA.
    frames = [(0, 15, 255, 0), (0, 0, 4, 0), (1, 6, 1, 4), (1, 700, 0, 0), (1, 355, 0, 1)]
    offset = index = 0
    out = bytearray()
    for start, end, size, count in [(10, 10, 39, 2), (11, 11, 729, 2), (12, 14, 353, 1)]:
        out.extend(wire.CALL.pack(start, end, offset, 2048, size, 1, 0, 2, count))
        for f in frames[index:index + count]:
            out.extend(wire.FRAME.pack(*f))
        offset += size
        index += count
    head = wire.HEADER.pack(len(out) + wire.HEADER.size, offset, 1, 3, 5, 0)
    return read_writes(BytesIO(head + out))


class TestOverlap(unittest.TestCase):
    def test_split_request_and_return_after_read(self):
        for peer in ("native", "tonic"):
            raw = fixture([0, 8, peer, "trace"])["raw"]
            w = intervals(writes(), raw, 1)
            self.assertEqual(w, {1: (10, 11, 11, 12, 14)})
            self.assertLess(raw["streams"][0][1], w[1][-1])

    def test_missing_eos_wrong_id_or_preface(self):
        raw = fixture([0, 8, "native", "trace"])["raw"]
        for index, bad in [(0, (0, 15, 0, 0)), (2, (3, 6, 1, 4)), (4, (1, 355, 0, 0))]:
            trace = writes()
            trace["frames"][index] = bad
            with self.assertRaises(ValueError):
                intervals(trace, raw, 1)
        with self.assertRaises(ValueError):
            intervals(dict(writes(), connects=2), raw, 1)
        raw["clients"] = [[1, 11, 82, 96]]
        with self.assertRaises(ValueError):
            intervals(writes(), raw, 1)

    def test_union_excludes_self_and_later_ids(self):
        rows = []
        for start, end in [(15, 28), (24, 38), (30, 51)]:
            s = [0] * 35
            s[3], s[15], s[32], s[33] = start-3, start-2, start, end
            rows.append(s)
        raw = dict(clients=[[1, 8, 59, 60], [3, 10, 59, 60], [5, 20, 59, 60]],
                   streams=rows, polls=[[0]*14 + [7, 57, 1]])
        held, _ = siblings(raw, {1, 3, 5})
        self.assertEqual(held[1], [])
        self.assertEqual(held[3], [[1, 5, 18, 1]])
        self.assertEqual(held[5], [[1, -5, 8, 1], [3, 4, 18, 1]])
        self.assertEqual(union(held[5], 0, 20), 18)
        self.assertEqual(union(held[5], 18, 20), 0)

    def test_paired_export_rejects_reassigned_sibling_and_missing_write(self):
        cfg = dict(pin=run.PIN, workers=2, blocks=1, trace_only=False, count=1,
                   hashes={k: str(i)*64 for i, k in enumerate(("obs", "stock", "socket.so"))},
                   offsets_ns=summarize.COLUMNS, latency_ns=summarize.METRICS,
                   client_probe="a"*64, writes=WRITE, older=OLDER)
        records = [cfg]
        for job in run.schedule(1, False):
            row = fixture(job)
            if job[-1] == "trace":
                with self.assertRaises(ValueError):
                    extract(row, job, 1, True)
                row["request"] = writes()
            records.append(extract(row, job, 1, True))
        records.append(dict(throttles=0))
        groups, _ = validate(records)
        self.assertEqual(groups[8, "native", False, True][0]["request_end"], 4)
        self.assertIsNone(groups[1, "tonic", False, True][0]["older"])
        native = next(r for r in records[1:-1] if r["job"][2:] == ["native", "trace"])
        native["follow"][0][-1] = [[1, 0, 12, 1]]
        with self.assertRaises(ValueError):
            validate(records)


if __name__ == "__main__":
    unittest.main()
