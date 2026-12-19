"""Compare generated repeated edits and mutable parses using kernel fixtures."""
import csv
import hashlib
import os
from pathlib import Path
import random
from runpy import run_path
import sys


def main(peers, binaries, experiment, out):
    driver = run_path(str(Path("bench/kernel/compare.py").resolve(strict=True)))
    out.mkdir()
    os.chdir(out)
    builds = {"base": "before", "current": experiment}
    if experiment != "edit":
        builds["edit"] = "edit"
    roles = [*builds, "upb", "upb-fast", "google"]
    with open("binaries.sha256", "x") as hashes:
        for role in roles:
            for prefix in [""] if role.startswith("upb") else ["", "records-"]:
                for suffix in [""] if role == "google" else ["", "-alloc"]:
                    name = prefix + role + suffix
                    build = builds.get(role)
                    target = binaries / (prefix + build + suffix) if build else peers / name
                    Path(name).symlink_to(target)
                    print(hashlib.sha256(target.read_bytes()).hexdigest(), name, sep="  ", file=hashes)
        for name in ("table", "records.pb"):
            Path(name).symlink_to(peers / name)
    with open("raw.csv", "x") as raw, open("alloc.csv", "x") as counts:
        samples = csv.writer(raw, lineterminator="\n")
        alloc = csv.writer(counts, lineterminator="\n")
        samples.writerow(["case", "operation", "block", "order", "role", "batch",
                          "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
        edits = (x for x in driver["batch_inputs"]() if x[1] == "parse_edit")
        trees = (x for x in driver["record_inputs"]() if x[1] == "parse_tree")
        for prefix, inputs in [("", edits), ("records-", trees)]:
            rng = random.Random(7164)
            program = {role: "./" + ("" if role.startswith("upb") else prefix) + role for role in roles}
            for name, op, n, args in inputs:
                for role in roles:
                    if role != "google":
                        metrics = driver["run_binary"](program[role] + "-alloc", args)
                        alloc.writerow([name, op, role, n, *map(int, metrics.split())])
                for block, order in enumerate(driver["orders"](roles, rng)):
                    for role in order:
                        result = driver["run_binary"](program[role], args)
                        samples.writerow([name, op, block, "/".join(order), role, n, *map(int, result.split())])
                print(name, op, flush=True)


if __name__ == "__main__":
    ref, bins, arm, out = sys.argv[1:]
    main(Path(ref).resolve(strict=True), Path(bins).resolve(strict=True), arm, Path(out))
