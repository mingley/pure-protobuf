"""Count allocation requests at every payload length from 40 to 81 bytes."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess

CASES = [(op + order, n) for op in ("read", "append") for order in ("front", "rear")
         for n in range(40, 82)]
BUILDS = ("base", "trial")


def capture():
    binaries = {b: "./" + b + ".alloc" for b in BUILDS}
    hashes = {b: hashlib.sha256(Path(path).read_bytes()).hexdigest() for b, path in binaries.items()}
    rows = {}
    for case, n in CASES:
        row = []
        for b in BUILDS:
            for peer in ("pbrs", "prost"):
                cmd = [binaries[b], peer, case, str(n), "1000"]
                result = subprocess.check_output(cmd, text=True).strip().split(",")
                if len(result) != 4 or any(int(k) % 1000 for k in result[2:]):
                    raise ValueError(f"unexpected totals for {cmd}")
                row.append([int(k) // 1000 for k in result[2:]])
        rows[case + str(n)] = row
    with open("allocations.json", "x") as f:
        json.dump({"sha256": hashes, "rows": rows}, f, separators=(",", ":"))
        f.write("\n")


def check_batches(rows):
    path = Path("paired.csv")
    if not path.exists():
        path = Path("paired.csv.gz")
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", newline="") as f:
        for batch in csv.DictReader(f):
            key = batch["case"]
            if batch["mode"] != "alloc" or key not in rows:
                continue
            index = (2 if batch["variant"] == "new" else 0) + (batch["peer"] == "prost")
            observed = [int(batch[k]) for k in ("calls", "bytes")]
            if observed != [int(batch["iters"]) * x for x in rows[key][index]]:
                raise ValueError(f"batch and sweep differ for {key}")


def report(meta, length=None):
    data = json.loads(Path("allocations.json").read_text())
    if data["sha256"] != {b: meta["sha256"][b + ".alloc"] for b in BUILDS}:
        raise ValueError("allocation sweep used different binaries")
    rows = data["rows"]
    if rows.keys() != {case + str(n) for case, n in CASES}:
        raise ValueError("incomplete allocation sweep")
    for case in sorted({k for k, _ in CASES}):
        smaller, larger = [], []
        for key, n in CASES:
            if key != case:
                continue
            row = rows[case + str(n)]
            base, prost, trial, other = row
            if prost != other or any(len(pair) != 2 or any(type(x) is not int or x <= 0 for x in pair)
                                     for pair in row):
                raise ValueError(f"inconsistent allocation counts for {case}{n}")
            if any(a > b for a, b in zip(trial, base)):
                larger.append(n)
            elif trial != base:
                smaller.append(n)
        if length is None:
            print(case, "smaller", len(smaller), "larger", len(larger), *larger)
    check_batches(rows)
    if length is not None:
        wide, short = divmod(length, 10)
        print(f"{length} payload bytes contain {short} one-byte and {wide} ten-byte IDs.")
        print("Each column shows allocation requests / bytes, including any growth.")
        print("operation     first         pbrs      trial      Prost")
        for operation in ("read", "append"):
            for order in (("front", "rear") if short else ("rear",)):
                before, prost, trial, _ = rows[operation + order + str(length)]
                first = "short" if order == "front" and short else "wide"
                print(f"{operation:13} {first:8}", *(f"{n:4} / {b:3}" for n, b in (before, trial, prost)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("length", type=int, nargs="?", default=48, metavar="BYTES")
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    if args.capture:
        capture()
    else:
        if not 40 <= args.length <= 81:
            parser.error("choose 40 to 81 payload bytes")
        os.chdir(Path(__file__).resolve().parent)
        report(json.loads(Path("paired.json").read_text()), args.length)
