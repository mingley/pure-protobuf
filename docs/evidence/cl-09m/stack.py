#!/usr/bin/env python3
"""Run a separate stack-only client check using the same binaries and pins."""
import argparse
import itertools
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

from pilot import OPS, SOURCES, check, pins, run, validate


def schedule():
    for i, (op, cap) in enumerate(itertools.product(OPS, (0, 5000000))):
        for role in (list(SOURCES) if i % 2 == 0 else list(SOURCES)[::-1]):
            yield dict(op=op, cap_us=cap, offer_us=0, role=role)


def capture(root, out):
    root = root.resolve()
    meta = json.loads((out / "manifest.json").read_text())
    check(meta["executable"] == pins(root), "binary changed")
    version = subprocess.check_output(["valgrind", "--version"], text=True).strip()
    with (out / "stack.jsonl").open("x") as log, TemporaryDirectory(dir=root) as temp:
        for i, case in enumerate(schedule()):
            file = Path(temp) / f"sample-{i}.massif"
            row = run(root, dict(meta, n=8), case, massif=file)
            validate(row, 8, warm=2)
            sizes = [int(x) for x in re.findall(r"^mem_stacks_B=(\d+)$", file.read_text(), re.M)]
            check(len(sizes) > 1 and max(sizes) > 0, "no stack data")
            saved = dict(case, ok=row["ok"], calls=row["calls"], errors=row["errors"],
                         tool=version, stack_bytes=sizes)
            print(json.dumps(saved, separators=(",", ":")), file=log, flush=True)
            print(case["op"], case["cap_us"], case["role"], max(sizes), flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("out", type=Path)
    args = p.parse_args()
    capture(args.root, args.out)
