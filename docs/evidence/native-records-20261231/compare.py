#!/usr/bin/env python3
"""Compare two pbrs builds with Prost and C upb, or print a saved run.

compare.py run DIR OUT.csv [--blocks N] [--cases PREFIX,...]
compare.py table SAMPLES.csv
DIR holds before, current, codec-plain, codec-fast and codec.pb. See replay.sh.
"""
import argparse
import csv
import json
import os
import random
import subprocess
from pathlib import Path
from statistics import median

CASES = """empty scalars name_3 name_23 name_31 name_80 blob_8 blob_4kib blob_1mib
envelope nested_2 nested_8 nested_64 rpc_sparse rpc_sparse_path rpc_mixed
tags_4 tags_64 tags_1024 chunks_4 chunks_64 chunks_1024 page_4 page_64 page_1024
orders_8 orders_128 fixed32_8 fixed32_256 fixed32_1mib fixed32_5mib
fixed64_8 fixed64_256 fixed64_1mib fixed64_5mib double_1mib""".split()
OPS = ("parse_owned", "read_all", "round_trip", "build")
ROLES = ("before", "pbrs", "prost", "upb", "upb-fast")


def run(args):
    root = args.dir.resolve()
    builds = {"before": ("before", "pbrs"), "pbrs": ("current", "pbrs"), "prost": ("current", "prost"),
              "upb": ("codec-plain", None), "upb-fast": ("codec-fast", None)}
    os.sched_setaffinity(0, {max(os.sched_getaffinity(0))})
    rng = random.Random(271027)

    def probe(role, case, op, iterations, samples=2):
        binary, codec = builds[role]
        head = [case, codec] if codec else [case]
        tail = [] if codec else [str(root / "codec.pb"), str(root / f"{case}.wire")]
        # Same argv[0] length for every build, since it shifts the stack.
        proc = subprocess.run(["codec", *head, op, str(iterations), str(samples), *tail],
                              executable=root / binary, capture_output=True, text=True)
        if proc.returncode:
            if codec and "has no build operation" in proc.stderr:
                return None
            raise RuntimeError(f"{role} {case} {op}: {proc.stderr}")
        return json.loads(proc.stdout)

    with args.csv.open("w", newline="") as file:
        out = csv.writer(file, lineterminator="\n")
        out.writerow(("block", "case", "operation", "backend", "iterations", "cpu_ns"))
        for case in CASES:
            if args.cases and not case.startswith(tuple(args.cases.split(","))):
                continue
            subprocess.run([root / "current", case, "pbrs", "parse_owned", "1", "1"], check=True,
                           env={**os.environ, "CODEC_WIRE": str(root / f"{case}.wire")})
            for op in OPS:
                trial = probe("pbrs", case, op, 3 if "mib" in case else 50, 1)
                if trial is None:
                    continue
                each = trial["samples"][0]["cpu_ns"] / trial["samples"][0]["iterations"]
                iterations = max(3, int(1e7 / max(each, 20)))
                for block in range(args.blocks):
                    order, checksums = list(ROLES), set()
                    rng.shuffle(order)
                    for role in order:
                        result = probe(role, case, op, iterations)
                        checksums.add(result["checksum"])
                        best = min(s["cpu_ns"] for s in result["samples"])
                        out.writerow((block, case, op, role, iterations, best))
                    assert len(checksums) == 1, (case, op, checksums)


def table(args):
    data = {}
    for row in csv.DictReader(args.csv.open()):
        value = int(row["cpu_ns"]) / int(row["iterations"])
        data.setdefault((row["case"], row["operation"]), {}).setdefault(row["backend"], {})[row["block"]] = value
    print("| Input | Work | Before | pbrs | Prost | C upb | FASTTABLE | vs before | vs Prost | vs C upb | vs FASTTABLE |")
    print("| --- | --- |" + " ---: |" * 9)
    for (case, op), roles in data.items():
        assert set(roles) == set(ROLES) and len({frozenset(v) for v in roles.values()}) == 1, (case, op)
        times = [f"{median(roles[r].values()):,.1f}" for r in ROLES]
        ratios = [f"{median(roles[r][b] / roles['pbrs'][b] for b in roles['pbrs']):.2f}×"
                  for r in ROLES if r != "pbrs"]
        print("|", " | ".join([case, op, *times, *ratios]), "|")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    sub = commands.add_parser("run")
    sub.add_argument("dir", type=Path)
    sub.add_argument("csv", type=Path)
    sub.add_argument("--blocks", type=int, default=8)
    sub.add_argument("--cases")
    sub.set_defaults(call=run)
    sub = commands.add_parser("table")
    sub.add_argument("csv", type=Path)
    sub.set_defaults(call=table)
    args = parser.parse_args()
    args.call(args)
