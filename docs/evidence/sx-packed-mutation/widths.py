"""Validate the second edit driver, including wide, prefilled and signed controls."""
from pathlib import Path
import json
import math
import sys

modes = "parse read append write rewrite edit first again forward".split()
keys = modes + ["shared-" + k for k in modes] + "mixed long singles signed prefilled".split()


def read(path):
    data = json.loads(path.read_text())
    if list(data) != keys:
        raise ValueError(f"wrong inputs in {path}")
    for mode, row in data.items():
        if set(row) != {"calls", "bytes", "ir"} or any(
            type(row[k]) is not int or row[k] < 0 for k in ("calls", "bytes")
        ) or type(row["ir"]) not in (int, float) or not math.isfinite(row["ir"]) or row["ir"] <= 0:
            raise ValueError(f"invalid counters for {mode} in {path}")
    return data


def compare(folder):
    base, trial, prost = (read(folder / f"{arm}.json") for arm in ("base", "trial", "prost"))
    print("mode,base.Ir,trial.Ir,prost.Ir,change,base.calls,trial.calls,prost.calls,base.bytes,trial.bytes,prost.bytes")
    for k in keys:
        costs = [r[k][field] for field in ("ir", "calls", "bytes") for r in (base, trial, prost)]
        print(k, *costs[:3], f"{(costs[1]/costs[0]-1)*100:+.3f}%", *costs[3:], sep=",")


if __name__ == "__main__":
    compare(Path(sys.argv[1]))
