"""Cross-check first and later accesses with the independent allocation batches."""
import argparse
import csv
from itertools import product
from pathlib import Path

from compare import HERE, study

INPUTS = ("empty", "one", "upper", "zero", "wide", "overlong", "pair", "four")
OWNERS = ("slice", "shared")
MESSAGES = ("Rpc32", "Ids32")
PEERS = ("pbrs", "prost")
COLUMNS = ("parse", "first", "again", "clone", "append", "write")


def report(build, root):
    measured, _ = study.work(build, root)
    rows = {}
    expected = set(product(MESSAGES, INPUTS, OWNERS, PEERS))
    with (root / f"{build}-stages.csv").open(newline="") as f:
        for row in csv.DictReader(f):
            key = tuple(row[k] for k in ("message", "input", "owner", "peer"))
            expected.remove(key)
            sizes = {k: tuple(int(row[f"{k}_{s}"]) for s in ("calls", "bytes")) for k in COLUMNS}
            if sizes["again"] != (0, 0) or min(min(pair) for pair in sizes.values()) < 0:
                raise ValueError((key, sizes))
            rows[key] = sizes
    if expected:
        raise ValueError(expected)
    print(build, len(rows), "allocation traces. Requests/bytes at each stage.")
    print("message  input  owner  peer   ", " ".join(f"{s:>7}" for s in COLUMNS))
    for key, sizes in rows.items():
        msg, case, owner, peer = key
        if case in ("one", "four"):
            print(f"{msg:8} {case:6} {owner:6} {peer:6}",
                  " ".join(f"{a}/{b}".rjust(7) for a, b in sizes.values()))
        if msg != "Rpc32" or case not in ("one", "pair", "four"):
            continue
        n = {"one": 1, "pair": 2, "four": 4}[case]
        for op, steps in (
            ("parse", ("parse",)),
            ("read", ("parse", "first")),
            ("cycle", ("parse", "first", "clone", "again")),
            ("readsend", ("parse", "first", "write")),
        ):
            name = ("share" if owner == "shared" else "") + op + str(n)
            if name in study.CASES:
                total = [sum(sizes[step][i] for step in steps) for i in range(2)]
                if total != measured[f"{peer}/{name}"][1:]:
                    raise ValueError((key, name, total))
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=HERE / "first")
    folder = parser.parse_args().results
    base = report("base", folder)
    trial = report("trial", folder)
    for key, before in base.items():
        after = trial[key]
        if before["parse"] != after["parse"] or (key[-1] == "prost" and before != after):
            raise ValueError(key)
    print("Trace totals match the corresponding allocation batches.")
