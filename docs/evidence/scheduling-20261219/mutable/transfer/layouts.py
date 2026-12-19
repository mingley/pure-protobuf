"""Separate empty-header and ownership changes across two release codegen settings."""
import csv
import hashlib
import os
from pathlib import Path
import random
from runpy import run_path
from statistics import median
import sys

ARMS = ["base", "header", "move", "both"]
BUILDS = ["default", "single"]
driver = run_path(str(Path("bench/kernel/compare.py").resolve()))
tables = run_path("bench/tables.py")


def selected(name, op):
    return (op in {"parse_edit", "clone_read", "parse_read", "parse_tree"}
            or (name == "empty" and op in {"clone", "encode", "scan"})
            or (name, op) in {("unique1", "encode"), ("draw4", "parse"), ("response_typical", "clone")})


def capture(root):
    os.chdir(root)
    with open("binaries.sha256", "x") as hashes:
        for prefix in ["", "records-"]:
            for build in BUILDS:
                for arm in ARMS:
                    path = Path(f"{prefix}{build}-{arm}")
                    print(hashlib.sha256(path.read_bytes()).hexdigest(), path.name, sep="  ", file=hashes)
    rng = random.Random(43321)
    with open("samples.csv", "x") as raw:
        writer = csv.writer(raw, lineterminator="\n")
        writer.writerow(["case", "operation", "layout", "batch", "block", "arm", "cpu_ns",
                         "batch_p50_ns", "batch_p99_ns"])
        for prefix, cases in [("", driver["batch_inputs"]), ("records-", driver["record_inputs"])]:
            for name, op, n, args in cases():
                if not selected(name, op):
                    continue
                for build in rng.sample(BUILDS, 2):
                    for b, order in enumerate(driver["orders"](ARMS, rng)):
                        for arm in order:
                            cmd = f"./{prefix}{build}-{arm}"
                            ns = [int(x) for x in driver["run_binary"](cmd, args).split()]
                            writer.writerow([name, op, build, n, b, arm, *ns])


def report(root):
    data = {}
    with (root / "samples.csv").open() as f:
        for r in csv.DictReader(f):
            key = r["case"], r["operation"], r["layout"]
            assert selected(*key[:2]) and key[2] in BUILDS
            cell = data.setdefault(key, {}).setdefault(int(r["block"]), {})
            arm = r["arm"]
            assert arm in ARMS and arm not in cell
            assert 0 < int(r["batch_p50_ns"]) <= int(r["batch_p99_ns"])
            cell[arm] = int(r["cpu_ns"]) / (256 * int(r["batch"]))
    assert len(data) == 108 and len({k[:2] for k in data}) == 54

    def rows(build):
        for (case, op, layout), pairs in sorted(data.items()):
            if build != layout:
                continue
            assert set(pairs) == set(range(8))
            for position in zip(*pairs.values(), strict=True):
                assert sorted(position) == sorted(ARMS * 2)
            comparisons = []
            for arm in ARMS[1:]:
                rates = [p["base"] / p[arm] for p in pairs.values()]
                comparisons.append(f"{median(rates):.3f}× ({sum(x > 1 for x in rates)}/8)")
            yield [case, op, f'{median(p["base"] for p in pairs.values()):,.1f}', *comparisons]

    for layout in BUILDS:
        print(f"\n### {layout}\n")
        tables["table"](["Case", "Work", "Before ns", "Empty header", "Transfer", "Both"], rows(layout))


if __name__ == "__main__":
    out = Path(sys.argv[1]).resolve()
    if "--capture" in sys.argv[2:]:
        capture(out)
    report(out)
