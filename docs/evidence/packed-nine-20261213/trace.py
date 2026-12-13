"""Count decoder calls for 1,000 fresh reads in joint or separately linked consumers."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
from subprocess import check_output
from tempfile import TemporaryDirectory

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--separate", action="store_true")
args = parser.parse_args()
controls = Path("controls")
ops = ["readnine", "readrange", "readmixed"]
if args.separate:
    ops += ["readlarge", "readpairs"]
executables = ("base", "trial") if args.separate else ("joint",)
hashes = {name + ".time": hashlib.sha256((controls / (name + ".time")).read_bytes()).hexdigest()
          for name in executables}
report = {"sha256": hashes if args.separate else hashes["joint.time"]}
for op in ops:
    result = report[op] = {}
    for variant in ("base", "trial"):
        binary = controls / (variant + ".time" if args.separate else "joint.time")
        with TemporaryDirectory() as temp:
            out = Path(temp) / "trace"
            check_output(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                          "--toggle-collect=packed_window", "--compress-strings=no", "--separate-callers=32",
                          "--callgrind-out-file=" + str(out),
                          binary, "pbrs", op, "256", "1000"], env=dict(os.environ, PK04R=variant))
            raw = out.read_text()
        total = int(re.search(r"^totals: (\d+)$", raw, re.M)[1])
        if not total or f"summary: {total}\n" not in raw:
            raise ValueError("incomplete profile")

        def calls(helper):
            pattern = rf"^cfn=pbrs::wire::{helper}.*packed_window.*\ncalls=(\d+)"
            return sum(map(int, re.findall(pattern, raw, re.M)))

        result[variant] = {"instructions_in_window": total, "wide_calls": calls("decode_wide_pair")}
        if args.separate:
            result[variant]["nine_run_calls"] = calls("decode_nine_run")
print(json.dumps(report, indent=2))
