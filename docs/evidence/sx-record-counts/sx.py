"""Repeat the SX packed-value control on two native builds and one Prost build."""
import argparse
import json
import os
import subprocess
from pathlib import Path
from statistics import median

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("path", type=Path)
parser.add_argument("--collect", action="store_true", help="write results to a new file")
args = parser.parse_args()
path = args.path
commands = {"base": ["base/codec-pbrs"], "trial": ["trial/codec-pbrs"],
            "prost": ["base/codec-pbrs", "--prost"]}
if args.collect:
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    with path.open("x") as out:
        for rep, order in enumerate(("base trial prost", "prost trial base", "trial base prost")):
            for label in order.split():
                exe, *flags = commands[label]
                rows = subprocess.check_output([exe, data, "--packed", *flags], text=True)
                for line in rows.splitlines():
                    out.write(json.dumps(dict(label=label, rep=rep, **json.loads(line))) + "\n")
                out.flush()
samples = {}
for line in path.read_text().splitlines():
    r = json.loads(line)
    key = r["label"], r["rep"], r["shape"]
    if (key in samples or r["op"] != "decode_packed"
            or r["impl"] != ("prost" if r["label"] == "prost" else "pbrs")
            or not (0 < r["min_ns"] <= r["ns"] < float("inf"))
            or r["bytes"] != {"large": 114754, "numbers": 3672}[r["shape"]] or r["n"] < 1):
        raise ValueError(f"invalid result {key}")
    samples[key] = r["ns"]
if len(samples) != 18:
    raise ValueError("expected 18 packed controls")
for shape in ["large", "numbers"]:
    for label in commands:
        ns = [samples[label, rep, shape] for rep in range(3)]
        print(shape, label, median(ns), ns)
