"""Exercise the deadline validator on synthetic slopes without starting a benchmark."""
import contextlib
import io
import itertools
import json
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch


def check(*modes, regression=False, omit=False):
    data = []
    for mode, op, cap, role, repeat in itertools.product(
            modes, ["unary", "burst", "tight"], [0, 5000000], ["base", "candidate"], range(3)):
        cost = 1000
        if role == "candidate":
            if cap and op == "burst":
                cost = 975
            if regression and not cap and op == "tight":
                cost = 1040
        for n in (32, 128 if mode == "cg" else 512):
            row = dict(dispatch="single", op=op, timeout_us=cap, mode=mode, role=role,
                       repetition=repeat, calls=n + 8, width=1024, stack_size=262144,
                       server_cpu="2", client_cpu="2", future=4272)
            if mode == "cg":
                row.update(ir=100000 + cost * n)
            else:
                row.update(alloc=32 + 14 * n, alloc_bytes=120000 + 19844 * n)
            data.append(json.dumps(row))
    if omit:
        data.pop()
    result = io.StringIO()
    with (contextlib.redirect_stdout(result),
          patch("pathlib.Path.read_text", return_value="\n".join(data)),
          patch.object(sys, "argv", ["gate.py", "synthetic", "--mode", *modes])):
        runpy.run_path(str(Path(__file__).with_name("gate.py")), run_name="__main__")
    return json.loads(result.getvalue().splitlines()[-1])


class Gate(unittest.TestCase):
    def test_finite_relief(self):
        result = check("cg", "count")
        self.assertEqual(result["result"], "screen passed")
        self.assertEqual(result["finite_ir_wins"], [["single", "burst", 5000000, "ir"]])

    def test_deadline_free_regression_overrides_finite_gain(self):
        result = check("cg", "count", regression=True)
        self.assertEqual(result["result"], "hold or incomplete")
        self.assertEqual(result["regressions"], [["single", "tight", 0, "ir"]])

    def test_each_single_mode_is_incomplete(self):
        for mode in ("cg", "count"):
            self.assertEqual(check(mode)["result"], "hold or incomplete")

    def test_missing_control_is_rejected(self):
        with self.assertRaises(KeyError):
            check("cg", "count", omit=True)


if __name__ == "__main__":
    unittest.main()
