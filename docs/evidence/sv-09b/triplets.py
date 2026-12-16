"""Balanced A/A/B timing control, one fixed baseline client per process pair."""
import argparse
import hashlib
import itertools
import random
import resource
from pathlib import Path

import run

resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
rng = random.Random(902)
cli = argparse.ArgumentParser()
cli.add_argument("--n", type=int, default=24000)
cli.add_argument("--blocks", type=int, default=2)
cli.add_argument("--op", nargs="+", default=["bidi", "upload"])
cli.add_argument("--server", default="3")
cli.add_argument("--client", default="0")
args = cli.parse_args()
args.mode = "time"
args.stack_size = 131072
same = Path("same/time")
base = Path("base/time")
same.parent.mkdir(exist_ok=True)
if not same.exists():
    same.hardlink_to(base)
assert hashlib.sha256(same.read_bytes()).digest() == hashlib.sha256(base.read_bytes()).digest()
orders = list(itertools.permutations(("base", "same", "owned")))
for block in range(args.blocks):
    rng.shuffle(orders)
    for index, order in enumerate(orders):
        rep = block * len(orders) + index
        rng.shuffle(args.op)
        for op in args.op:
            for role in order:
                run.run(args, role, op, args.n, 54, rep)
