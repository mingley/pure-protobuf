"""Measure three builds on 48-byte fields and check the matched Prost controls."""
import argparse
import csv
import gzip
from hashlib import sha256
import json
from pathlib import Path
from subprocess import check_output

BUILDS = ("base", "first", "trial")
CASES = [op + suffix for op in ("read", "append")
         for suffix in ("front", "rear", "one", "two", "three")]


def run(build, peer, case):
    out = check_output(["./" + build + ".alloc", peer, case, "48", "1000"], text=True)
    _, _, calls, size = map(int, out.strip().split(","))
    if calls % 1000 or size % 1000:
        raise ValueError("allocation totals changed within the batch")
    return [calls // 1000, size // 1000]


def capture():
    def column(case):
        peers = [run(b, "prost", case) for b in BUILDS]
        if peers.count(peers[0]) != len(peers):
            raise ValueError("Prost allocations differ across binaries")
        return [run(b, "pbrs", case) for b in BUILDS] + [peers[0]]

    files = [b + "." + suffix for b in BUILDS for suffix in ("time", "alloc")]
    data = dict(sha256={f: sha256(Path(f).read_bytes()).hexdigest() for f in files},
                rows={s + "48": column(s) for s in CASES})
    with open("prefix.json", "x") as out:
        json.dump(data, out, indent=2)
        out.write("\n")


def check(root):
    data = json.loads((root / "prefix.json").read_text())
    meta = json.loads((root / "paired.json").read_text())
    for key, digest in meta["sha256"].items():
        if digest != data["sha256"][key]:
            raise ValueError("paired run used another " + key)
    rows = data["rows"]
    if set(rows) != {case + "48" for case in CASES}:
        raise ValueError("missing prefix case")
    source = root / "paired.csv"
    opener = open
    if not source.exists():
        source, opener = source.with_suffix(".csv.gz"), gzip.open
    with opener(source, "rt") as f:
        for batch in csv.DictReader(f):
            if batch["case"] not in rows or batch["mode"] != "alloc":
                continue
            index = 3 if batch["peer"] == "prost" else 2 if batch["variant"] == "new" else 0
            pair = rows[batch["case"]][index]
            if [int(batch["iters"]) * n for n in pair] != [int(batch[k]) for k in ("calls", "bytes")]:
                raise ValueError("allocation counters disagree on " + batch["case"])
    print("Requests / bytes per operation")
    print("case                base      first      trial      Prost")
    for name, values in rows.items():
        print(f"{name:14}", *(f"{n:3}/{size:<6}" for n, size in values))
    for op in ("readrear48", "readtwo48"):
        costs = [json.loads((root / "profiles" / op / (b + "-profile.json")).read_text())
                 for b in BUILDS]
        print(op, "instructions", *(d["total"] for d in costs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--results", type=Path, default=Path(__file__).resolve().parent)
    args = parser.parse_args()
    if args.capture:
        capture()
    else:
        check(args.results)
