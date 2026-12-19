"""Keep client reassembly diagnostics separate from endpoint timings."""

import unittest
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace


MEASURE = run_path(str(Path(__file__).resolve().parents[1] / "bench/rpc.py"))["measure"]


class CopyMeasurements(unittest.TestCase):
    def setUp(self):
        self.counts = dict(scope="process_including_warmup", carry_calls=2, carry_bytes=8,
                           chunk_slices=1, chunk_slice_bytes=8)
        self.metrics = dict(client_frame_counts=self.counts,
                            e2e_latency_nanos=dict(histogram=dict(total_count=2)))

    def measure(self, instrumented=True):
        def run(options, cell, path, *, server_binary):
            self.assertEqual((options.binary, server_binary), ("fixed", "candidate"))
            return dict(passed=True, metrics=self.metrics)

        args = SimpleNamespace(calls=2, allocations=False, copy_client=instrumented)
        return MEASURE(run, args, Path("results"), "fixed", "candidate",
                       dict(repeat=0, first_response=False))

    def test_copy_run_reports_counts_without_rates(self):
        self.assertEqual(self.measure(), dict(calls=2, carry_calls=2, carry_bytes=8,
                                             chunk_slices=1, chunk_slice_bytes=8))

    def test_reject_instrumented_timing(self):
        with self.assertRaisesRegex(ValueError, "uninstrumented"):
            self.measure(instrumented=False)

    def test_reject_missing_negative_or_contaminated_counts(self):
        for invalid in ({}, dict(self.counts, carry_bytes=-1), dict(self.counts, carry_calls=True)):
            self.metrics["client_frame_counts"] = invalid
            with self.assertRaisesRegex(ValueError, "copy-counts"):
                self.measure()
        self.metrics.update(client_frame_counts=self.counts, warmup_successful_rpcs=1)
        with self.assertRaisesRegex(ValueError, "warmup"):
            self.measure()
