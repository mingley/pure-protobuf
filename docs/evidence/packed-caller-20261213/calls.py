"""Count calls inside the same generated reads that supplied the CPU samples."""
import csv
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
READS = ("sharesingle", "sharesplit", "shareeight", "slicesplit")
CASES = [(name, size) for name in READS for size in (16, 256)]
CASES += [("readrear", size) for size in (45, 46, 48, 55, 56)]


def capture():
    binary = Path("trial.time")
    traces = {}
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "trace"
        for name, size in CASES:
            subprocess.run([
                "valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                "--toggle-collect=packed_window", "--compress-strings=no", "--separate-callers=32",
                "--callgrind-out-file=" + str(path), "./trial.time", "pbrs", name, str(size), "1000",
            ], check=True, stdout=subprocess.DEVNULL)
            raw = path.read_text()
            row = {"ir": int(re.search(r"^totals: (\d+)$", raw, re.M)[1])}
            for key, fn in (("bulk", "bulk_decode_varints"), ("tail", "append_single_byte_tail")):
                calls = re.findall(
                    rf"^cfn=pbrs::wire::{fn}.*packed_window.*\ncalls=(\d+)", raw, re.M
                )
                row[key] = sum(map(int, calls))
            traces[name + str(size)] = row
    with open("calls.json", "x") as out:
        json.dump({"sha256": hashlib.sha256(binary.read_bytes()).hexdigest(), "reads": traces},
                  out, indent=2)
        out.write("\n")


def report(directory):
    trace = json.loads((directory / "calls.json").read_text())
    paired = json.loads((directory / "paired.json").read_text())
    if trace["sha256"] != paired["sha256"]["trial.time"]:
        raise ValueError("wrong timing binary")
    path = directory / "paired.csv"
    with (path.open() if path.exists() else gzip.open(path.with_suffix(".csv.gz"), "rt")) as f:
        counts = {(r["case"], r["variant"], int(r["iters"])): int(r["ir"])
                  for r in csv.DictReader(f) if r["mode"] == "ir" and r["peer"] == "pbrs"}
    print("case              bulk calls   helper calls   extra instructions per read")
    for name, size in CASES:
        case = name + str(size)
        row = trace["reads"][case]
        if (row["ir"] != counts[case, "new", 1000] or row["tail"] > row["bulk"]
                or row["bulk"] % 1000 or row["tail"] % 1000):
            raise ValueError(f"invalid profile for {case}")
        base, new = [(counts[case, b, 1000] - counts[case, b, 500]) / 500 for b in ("base", "new")]
        print(f"{case:16} {row['bulk']//1000:10} {row['tail']//1000:14} {new-base:21g}")
    if trace["reads"]["readrear48"]["tail"] != 1000:
        raise ValueError("expected one helper call for the 48-byte input")


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture()
        report(Path.cwd())
    elif len(sys.argv) == 1:
        report(HERE)
    else:
        sys.exit("usage: calls.py [--capture]")
