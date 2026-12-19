"""Keep client reassembly diagnostics separate from endpoint timings."""

import unittest
from pathlib import Path
from runpy import run_path
from tempfile import TemporaryDirectory
from types import SimpleNamespace


MEASURE = run_path(str(Path(__file__).resolve().parents[1] / "bench/rpc.py"))["measure"]


class BenchmarkTables(unittest.TestCase):
    def test_upload_selector_narrows_only_the_requested_case(self):
        bench = run_path(str(Path(__file__).resolve().parents[1] / "bench/rpc.py"))
        args = SimpleNamespace(uploads=None, replies=None, shape=None, direct_replies=False,
                               first_response=False)
        self.assertEqual(len(bench["workloads"](args)), 9)
        for n in (8, 128):
            args.uploads = n
            self.assertEqual(bench["workloads"](args), [("client_stream", n)])

    def test_upload_selector_rejects_response_options(self):
        from contextlib import redirect_stderr
        from io import StringIO
        from unittest.mock import patch

        bench = run_path(str(Path(__file__).resolve().parents[1] / "bench/rpc.py"))
        for option in (["--first-response"], ["--direct-replies"], ["--replies", "8"],
                       ["--shape", "unary"]):
            argv = ["rpc.py", "bench", "output", "--uploads", "8", *option]
            with self.subTest(option=option), patch("sys.argv", argv), redirect_stderr(StringIO()):
                with self.assertRaises(SystemExit) as error:
                    bench["main"]()
                self.assertEqual(error.exception.code, 2)

    def test_connections_must_match_the_client_invocation_exactly_once(self):
        verify = run_path(str(Path(__file__).resolve().parents[1] / "bench/tables.py"))["verify_connections"]
        base = ["taskset", "-c", "1,2", "rpc-bench", "load"]
        verify("4", [*base, "--connections=4"])
        for invalid in ([], ["--connections=1"], ["--connections=4"] * 2,
                        ["--connections=4", "--connections", "1"]):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "connections"):
                verify("4", [*base, *invalid])

    def test_matched_table_rejects_client_only_worker_change(self):
        rpc = run_path(str(Path(__file__).resolve().parents[1] / "bench/tables.py"))["rpc"]
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "samples.csv"
            path.write_text("workers,client_workers,shape,stream_messages,client,server,repeat\n"
                            "2,1,unary,1,native,tonic,0\n")
            with self.assertRaisesRegex(ValueError, "unequal worker counts"):
                rpc(SimpleNamespace(csv=[path]))

    def test_worker_counts_match_both_endpoint_environments(self):
        verify = run_path(str(Path(__file__).resolve().parents[1] / "bench/tables.py"))["verify_workers"]
        row = dict(workers="2")
        report = dict(cell=dict(workers=2), environment=dict(TOKIO_WORKER_THREADS="2"))
        verify(row, report)
        report["client_environment"] = dict(TOKIO_WORKER_THREADS="1")
        with self.assertRaisesRegex(ValueError, "client workers"):
            verify(row, report)
        row["client_workers"] = "1"
        with self.assertRaisesRegex(ValueError, "client workers"):
            verify(row, report)
        report["cell"]["client_workers"] = 1
        verify(row, report)
        report["environment"]["TOKIO_WORKER_THREADS"] = "3"
        with self.assertRaisesRegex(ValueError, "server workers"):
            verify(row, report)

    def test_pairs_within_blocks_before_taking_the_median(self):
        rows = run_path(str(Path(__file__).resolve().parents[1] / "bench/tables.py"))["case_rows"]
        data = {("values", "read_all"): {
            0: dict(before=1, pbrs=2, prost=10),
            1: dict(before=8, pbrs=4, prost=4),
            2: dict(before=9, pbrs=12, prost=24),
        }}
        self.assertEqual(list(rows(data, "pbrs", "before", ["prost"])), [
            ["values", "read_all", "8.0", "4.0", "10.0", "1/3", "0.75×", "2.00×", "2.67×"],
        ])

    def test_fixed_server_uses_paired_rates_and_counts_strict_wins(self):
        rows = run_path(str(Path(__file__).resolve().parents[1] / "bench/tables.py"))["rpc_rows"]
        key = ("unary", 1)
        blocks = {}
        names = ("native", "tonic", "before")
        for i, rates in enumerate([(20, 20, 40), (30, 10, 60), (40, 80, 10)]):
            blocks[i] = {
                (client, "tonic"): dict(rpc_s=rate, calls=2000, client_cpu_s=0.02,
                                        p50_ns=1500, p99_ns=7000, first_p99_ns=6000)
                for client, rate in zip(names, rates, strict=True)
            }
        row, = rows({key: blocks}, [key], names, "client", True)
        self.assertEqual(row, ["unary × 1", "30", "20", "40", "1.000× · 1/3", "0.500× · 1/3",
                               "10.0 / 10.0", "1.5 / 1.5", "—", "—"])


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
        cell = dict(repeat=0, first_response=False, shape="server_stream",
                    payload_bytes=4, stream_messages=1, compression="identity")
        return MEASURE(run, args, Path("results"), "fixed", "candidate", cell)

    def test_copy_run_reports_counts_without_rates(self):
        self.assertEqual(self.measure(), dict(calls=2, carry_calls=2, carry_bytes=8,
                                             chunk_slices=1, chunk_slice_bytes=8))

    def test_reject_instrumented_timing(self):
        with self.assertRaisesRegex(ValueError, "uninstrumented"):
            self.measure(instrumented=False)

    def test_count_copied_envelopes_once_and_reject_incomplete_frames(self):
        self.counts["carry_bytes"] = 18
        self.assertEqual(self.measure()["carry_bytes"], 18)
        for key, value in (("carry_bytes", 7), ("carry_bytes", 19), ("chunk_slices", 2)):
            self.metrics["client_frame_counts"] = {**self.counts, key: value}
            with self.assertRaisesRegex(ValueError, "response bytes"):
                self.measure()

    def test_reject_missing_negative_or_contaminated_counts(self):
        for invalid in ({}, dict(self.counts, carry_bytes=-1), dict(self.counts, carry_calls=True)):
            self.metrics["client_frame_counts"] = invalid
            with self.assertRaisesRegex(ValueError, "copy-counts"):
                self.measure()
        self.metrics.update(client_frame_counts=self.counts, warmup_successful_rpcs=1)
        with self.assertRaisesRegex(ValueError, "warmup"):
            self.measure()
