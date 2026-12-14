"""Check the per-operation traces against the independent allocation windows."""
import argparse
import csv
import gzip
from itertools import product
from pathlib import Path

from clones import COLD, WARM

HERE = Path(__file__).resolve().parent
STEPS = ("parse clone-cold read-copy first-output repeat-output first-read clone-read "
         "read-warm-copy edit edit-output cached-output clone-edit copy-output").split()


def load(folder, build):
    rows = {}
    with (folder / (build + ".csv")).open() as f:
        for row in csv.DictReader(f):
            key = tuple(row[k] for k in ("message", "ownership", "ids", "peer", "stage"))
            pair = tuple(int(row[k]) for k in ("calls", "bytes"))
            if key in rows or min(pair) < 0 or bool(pair[0]) != bool(pair[1]):
                raise ValueError((build, key, pair))
            rows[key] = pair
    for prefix in product(("ids", "rpc"), ("slice", "share"), ("0", "1", "4", "16"), ("pbrs", "prost")):
        values = {stage: rows[prefix + (stage,)] for stage in STEPS}
        if (values["read-warm-copy"] != (0, 0) or values["first-read"] != values["read-copy"]
                or values["first-output"] != values["repeat-output"]
                or values["edit-output"] != values["copy-output"]):
            raise ValueError((prefix, values))
        if prefix[2] == "0" and any(values[k] != (0, 0) for k in STEPS[:8]):
            raise ValueError(f"empty input allocated for {prefix}")
    if len(rows) != 32 * len(STEPS):
        raise ValueError("unexpected stage")
    return rows


def check_batches(folder, rows):
    expected = {}
    for (msg, mode, n, peer, stage), pair in rows.items():
        prefix = "copy" + ("rpc" if msg == "rpc" else "") + ("share" if mode == "share" else "")
        suffix = {"clone-cold": "cold", "clone-read": "read", "clone-edit": "edited"}.get(stage)
        if suffix:
            expected[prefix + suffix + n, peer] = pair
    path = folder / "paired.csv"
    overlap = {key for key in expected if key[0] in (COLD | WARM)}
    required = set(product(overlap, ("base", "new"), ("0", "1")))
    seen = set()
    with (path.open() if path.exists() else gzip.open(folder / "paired.csv.gz", "rt")) as f:
        for row in csv.DictReader(f):
            name = row["case"], row["peer"]
            if row["mode"] != "alloc" or name not in expected:
                continue
            key = name, row["variant"], row["block"]
            if key in seen or int(row["iters"]) != 2000 or any(
                int(row[k]) != count * 2000 for k, count in zip(("calls", "bytes"), expected[name])
            ):
                raise ValueError(f"bad allocation total for {key}")
            seen.add(key)
    if len(overlap) != 13 * 2 or seen != required:
        raise ValueError("expected 13 overlapping clone cases from each reader and build")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    trace = load(args.results, "base")
    if trace != load(args.results, "trial"):
        raise ValueError("allocation behavior changed")
    check_batches(args.results, trace)
    print("416 stage counts matched. Clone batches agree on all 13 common cases.")
    print("One ID on a slice, allocation requests and bytes")
    for phase in STEPS:
        print(f"{phase:16}", *(f"{msg}.{peer} {trace[msg, 'slice', '1', peer, phase]}"
              for msg, peer in (("ids", "pbrs"), ("rpc", "pbrs"), ("ids", "prost"))))
