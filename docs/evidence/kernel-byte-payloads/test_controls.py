"""From the repo root, run python3 -B path/to/test_controls.py."""
from contextlib import redirect_stdout
from io import StringIO
from itertools import pairwise
import json
from pathlib import Path
from runpy import run_path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import controls as c


class Controls(unittest.TestCase):
    def test_real_inputs_and_cardinalities(self):
        canonical = dict(run_path("docs/evidence/kernel-byte-headers/fixtures.py")["cases"]())
        cases = {k: (f, v) for k, _, f, v in c.messages()}
        self.assertEqual(len(cases), 13)
        for name, (field, values) in cases.items():
            valid = c.wire(field, values)
            self.assertLess(len(valid), 32768)
            self.assertEqual(field, 2 if name == "labels16" else 1)
            if name != "split1024":
                ref = canonical[f"b{len(values)}-{len(values[0])}"]
                self.assertEqual(len(valid), len(ref))
        self.assertEqual(c.wire(*cases["empty1024"]), canonical["b1024-0"])
        for key in ("unique8", "unique256", "unique1024", "long32", "sentinel1024"):
            values = cases[key][1]
            self.assertEqual(len(set(values)), len(values))
        self.assertTrue(all(x[:1] == b"<" and x[-1:] == b">" for x in cases["sentinel1024"][1]))
        self.assertEqual(sum(a == b for a, b in pairwise(cases["pairs1024"][1])), 512)
        self.assertEqual(len(set(cases["same1024"][1])), 1)
        self.assertEqual(cases["split1024"][1][7::8], [b""] * 128)
        for n in (4, 16, 32):
            self.assertEqual(len(set(cases[f"draw{n}"][1])), n)
        self.assertEqual(len({v.decode() for v in cases["labels16"][1]}), 16)

    def test_heap_width_and_peak(self):
        simple = "7 64 48 56 32 40"
        for fields, wrong, row in ((12, 14, simple), (14, 12, simple + " 56")):
            self.assertEqual(len(c.heap_rows(f"{row}\n{row}\n", fields)), 2)
            with self.assertRaises(ValueError):
                c.heap_rows(f"{row}\n{row}\n", wrong)
        for peak in (47, 65):
            with self.assertRaises(ValueError):
                c.heap_rows(f"{simple} {peak}\n{simple} 48\n", 14)

    def test_changed_input_fails_before_measurement(self):
        with TemporaryDirectory() as tmp:
            dest = Path(tmp)
            (dest / "data").mkdir()
            (dest / "data" / "unique8").write_bytes(b"")
            with patch.object(c.timing, "measure") as driver, self.assertRaises(ValueError):
                c.measure(dest)
            driver.assert_not_called()

    def test_complete_orders_and_exact_threshold(self):
        # Use synthetic values here. Each row reaches exactly 3/2.
        rows = []
        for key, order in c.timing.schedule(c.SIZES):
            row = dict(case=key, n=c.SIZES[key])
            for arm in order:
                row[arm] = [3 if arm == "upb" else 2, 1, 1]
            rows.append(row)
        self.assertEqual(len(rows), 24 * 13)
        with TemporaryDirectory() as tmp:
            dest = Path(tmp)
            output = StringIO()

            def save():
                (dest / "timing.jsonl").write_text("\n".join(map(json.dumps, rows)))

            save()
            with redirect_stdout(output):
                c.report(dest)
            self.assertEqual(len(output.getvalue().splitlines()), 14)
            self.assertTrue(all(s.endswith(" 24") for s in output.getvalue().splitlines()[1:]))
            rows[0]["base"][0] = True
            save()
            with self.assertRaises(ValueError):
                c.report(dest)
            rows.pop(0)
            save()
            with self.assertRaises(ValueError):
                c.report(dest)


if __name__ == "__main__":
    unittest.main()
