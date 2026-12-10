"""Exercise the offered-load report against the archived captures."""

import gzip
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent


def run_report(results):
    return subprocess.run(
        [sys.executable, "-B", str(ROOT / "report.py"), "--results", str(results)],
        capture_output=True, text=True,
    )


class ReportScheduleTest(unittest.TestCase):
    def test_original_two_block_results(self):
        report = run_report(ROOT)
        self.assertEqual(report.returncode, 0, report.stderr)
        self.assertEqual(report.stdout.splitlines()[-2:], [
            "native rates passing in both burst blocks: [2000, 16000]",
            "tonic rates passing in both burst blocks: [2000, 8000]",
        ])

    def test_duplicate_and_missing_native_8000_block(self):
        timing = json.loads(gzip.decompress((ROOT / "timing.json.gz").read_bytes()))
        cells = timing["cells"]
        first, second = [i for i, r in enumerate(cells) if r["role"] == "native" and r["rate"] == 8000]
        self.assertEqual([cells[i]["block"] for i in (first, second)], [1, 2])
        with tempfile.TemporaryDirectory() as tmp:
            results = Path(tmp)
            for archive in ("cpu.json.gz", "alloc.json.gz"):
                shutil.copyfile(ROOT / archive, results / archive)
            for replacement, error in (([cells[second]], "differs from schedule"), ([], "requires 18 cells")):
                with self.subTest(error=error):
                    changed = cells.copy()
                    changed[first:first + 1] = replacement
                    data = json.dumps({**timing, "cells": changed}).encode()
                    (results / "timing.json.gz").write_bytes(gzip.compress(data, mtime=0))
                    report = run_report(results)
                    self.assertNotEqual(report.returncode, 0)
                    self.assertIn(error, report.stderr)
                    self.assertEqual(report.stdout, "")


if __name__ == "__main__":
    unittest.main()
