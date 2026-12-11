"""Replay archived cells and check that corrupt or missing controls fail closed."""

import unittest

import report


class Replay(unittest.TestCase):
    def test_both_blocks_and_paced_controls(self):
        for mode in report.MODES:
            rows = report.verify(report.read(report.HERE, mode), mode)
            self.assertEqual(len(rows), 18)
            self.assertEqual(sum(r["gap_ms"] > 0 for r in rows), 2)
        timed = report.read(report.HERE, "timing")["cells"]
        self.assertEqual(sum(r["metrics"]["queue_overflows"] for r in timed), 7756)
        self.assertEqual(
            [r["role"] for r in timed if r["rate"] == 16000 and report.in_budget(r)],
            ["native", "native"],
        )

    def test_no_missing_or_duplicate_cells(self):
        doc = report.read(report.HERE, "timing")
        rows = doc["cells"]
        rows.pop()
        with self.assertRaisesRegex(ValueError, "expected 18"):
            report.verify(doc, "timing")
        rows.append(rows[0])
        with self.assertRaisesRegex(ValueError, "schedule slot"):
            report.verify(doc, "timing")

    def test_same_host_budget(self):
        docs = {mode: report.read(report.HERE, mode) for mode in report.MODES}
        docs["cpu"]["quota"] = "100000 100000"
        with self.assertRaisesRegex(ValueError, "changed quota"):
            report.verify_sweeps(docs)

    def test_controls(self):
        for mode, error, mutate in [
            ("timing", "wrong server", lambda r: r["server_ready"].update(transport="native")),
            ("timing", "client args", lambda r: r["client_args"].remove("--connections=1")),
            ("timing", "population", lambda r: r["metrics"].update(queue_overflows=0)),
            ("timing", "scheduling lag", lambda r: r["metrics"]["scheduling_lag_nanos"].update(p99=0)),
            ("timing", "scheduling lag", lambda r: r["metrics"].update(duration_nanos=1)),
            ("timing", "throughput", lambda r: r["metrics"].update(throughput_qps=999999)),
            ("cpu", "trailer count", lambda r: r.update(trailing_headers=0)),
            ("cpu", "checkpoints", lambda r: r["marks"].pop(1)),
            ("alloc-client", "hook placement", lambda r: r.update(server_hooks=[report.ALLOC])),
            ("alloc-server", "allocation counter", lambda r: r["marks"][-1].__setitem__(4, 0)),
        ]:
            with self.subTest(mode=mode, error=error):
                doc = report.read(report.HERE, mode)
                row = next(r for r in doc["cells"] if r["metrics"]["queue_overflows"])
                mutate(row)
                with self.assertRaisesRegex(ValueError, error):
                    report.verify(doc, mode)


if __name__ == "__main__":
    unittest.main()
