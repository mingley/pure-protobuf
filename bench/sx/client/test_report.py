from contextlib import redirect_stdout
from io import StringIO
import unittest

import report


def sample(case, client, phase, rep):
    transport, load, kind = case
    conns, depth = (1, 1) if load == "pingpong" else (16, 8)
    seconds = 5 if phase == "time" else 3
    rate = {"1": 4000, "2": 1000, "3": 2000}[rep]
    row = dict(
        impl="tonic", transport=transport, kind=kind, load=load,
        cores="1", in_flight=conns * depth, rep=rep, errors=0,
        calls=seconds * rate, calls_per_s=rate, seconds=seconds,
        loadgen_cpu_s=seconds / 2, server_cpu_s=seconds, server_cpu_us_per_call=1e6 / rate,
        server_rss_kb=5000, server_hwm_kb=5800, p50_us=40, p99_us=100, p999_us=200,
    )
    row["pass"] = phase
    if client != "loadgen":
        row.update(client=client, conns=conns, depth=depth, threads=1, warmup=2,
                   payload_bytes=54, framed_bytes_per_direction=59, client_rss_kb=5000,
                   client_hwm_kb=5100, client_cpu_us_per_call=5e5 / rate)
    if phase == "alloc":
        row.update(dict.fromkeys(report.ALLOC_FIELDS, 3))
    return row


class ReportTest(unittest.TestCase):
    def setUp(self):
        self.rows = [sample(*key) for key in report.schedule()]

    def test_complete_and_median_keeps_corresponding_counters(self):
        data = report.read(self.rows, "tonic")
        self.assertEqual(len(data), 88)
        row = report.median(data, report.CASES[0], "pbrs")
        self.assertEqual(row["rep"], "3")
        self.assertEqual(row["client_cpu_us_per_call"], 250)

    def test_report_keeps_client_order_and_uses_paired_repeats(self):
        # pbrs leads once, ties once and loses once, with equal medians.
        self.rows[0].update(calls_per_s=5000, calls=25000, client_cpu_us_per_call=100, server_cpu_us_per_call=200)
        self.rows[24].update(calls_per_s=1250, calls=6250, client_cpu_us_per_call=400, server_cpu_us_per_call=800)
        self.rows[0]["client_hwm_kb"] = 9999
        data = report.read(self.rows, "tonic")
        output = StringIO()
        with redirect_stdout(output):
            report.report(data)
            report.diagnostics(data)
        lines = output.getvalue().splitlines()
        self.assertIn("2,000 | 2,000 | 2,000 | 1.000×", lines[2])
        self.assertIn("1/3 | 1/3 | 0.800–1.250×", lines[13])
        self.assertIn("5,100 / 5,100", lines[13])

    def test_rejects_missing_duplicated_or_reordered_samples(self):
        for rows in [self.rows[:-1], self.rows + self.rows[:1],
                     [self.rows[1], *self.rows[1:]], self.rows[::-1]]:
            with self.assertRaises(ValueError):
                report.read(rows, "tonic")

    def test_whole_second_starts_allow_rounding_and_pauses(self):
        self.rows[0].update(seconds=5.001, calls_per_s=self.rows[0]["calls"] / 5.001)
        start = 10000
        for row in self.rows:
            row["start"] = str(start)
            start += int(row["seconds"])
        self.rows[-1]["start"] = start + 3600
        self.assertEqual(len(report.read(self.rows, "tonic")), 88)

    def test_rejects_raw_h2_samples_from_an_earlier_run(self):
        for i, row in enumerate(self.rows):
            # An SX server sweep can have the same workload tags on raw h2.
            row["start"] = str(7 * i + (10000 if "client" in row else 1000))
        with self.assertRaisesRegex(ValueError, "row 3: start precedes"):
            report.read(self.rows, "tonic")

    def test_rejects_partial_invalid_or_overlapping_starts(self):
        for i, row in enumerate(self.rows):
            row["start"] = 10000 + 7 * i
        for value in (None, True, "1000\uff17", " 10007", 10007.5, -1, 10000, 10004):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "row 2: .*start"):
                self.rows[1]["start"] = value
                report.read(self.rows, "tonic")
        self.rows[1]["start"] = 10007
        self.rows[0].pop("start")
        with self.assertRaisesRegex(ValueError, "row 1: missing or invalid start tag"):
            report.read(self.rows, "tonic")

    def test_rejects_wrong_geometry_instrumentation_and_corrupted_samples(self):
        for i, field, value in [
            (0, "client", "tonic"), (2, "client", "loadgen"), (0, "errors", 1),
            (0, "warmup", 0.3), (0, "seconds", 0.35), (0, "impl", "go"),
            (0, "threads", 2), (0, "client_thread", {}), (0, "client_allocs_per_call", 3),
            (0, "payload_bytes", 53), (0, "framed_bytes_per_direction", 54),
            (6, "depth", 4), (6, "conns", 8), (6, "in_flight", 1),
            (0, "p99_us", 20), (0, "p50_us", float("nan")),
            (0, "client_cpu_us_per_call", 20), (2, "server_cpu_us_per_call", 15),
            (2, "calls_per_s", 2500), (2, "calls", 0), (2, "loadgen_cpu_s", float("inf")),
            (-1, "client_alloc_bytes_per_call", 0), (-1, "allocs_per_call", None),
        ]:
            with self.subTest(field=field, i=i):
                rows = self.rows.copy()
                rows[i] = {**rows[i], field: value}
                with self.assertRaises(ValueError):
                    report.read(rows, "tonic")


if __name__ == "__main__":
    unittest.main()
