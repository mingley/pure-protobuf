"""Replay or measure packed field reads in a generated RPC-shaped message."""
import argparse
import os
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import summarize

# Choose iterations by operation. Suffixes count empty runs for empty/send
# and initial IDs for the rest. Prefix 'share' includes one Bytes clone.
TARGET = dict(empty1=80000, empty8=40000, shareempty1=56000, shareempty8=36000,
              fixedempty1=80000, fixedempty8=40000, fixedshareempty1=56000, scalarempty1=56000)
MIX = dict(send8=40000, fullsend1=6000, lead1=40000, mixed16=8000,
           fullmixed16=5000, sharemixed16=8000, fixedmixed16=9000)
ORDINARY = dict(read0=120000, scalarread0=100000, read1=48000, shareread1=36000,
                read16=32000, read256=6000, parse256=6500, split256=4000,
                fullread16=7500, sharesplit256=4000, fixedread1=48000, fixedread16=32000,
                fixedsplit256=6000, fixedfullread16=7000, forward1=26000, fullforward16=5500,
                edit1=22000, fulledit16=5000, clone1=68000, cycle1=20000,
                sharecycle16=15000, fullsharecycle16=5000)
shared.CASES = TARGET | MIX | ORDINARY
shared.READS = tuple(re.sub(r"(\d+)$", r"_\1", key) for key in shared.CASES)
shared.tails.N = 512


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    opt = parser.add_mutually_exclusive_group()
    opt.add_argument("--capture", type=int, metavar="SECOND_CPU")
    opt.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a second allowed CPU")
    a = shared.process("paired", first)
    b = shared.process("long", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("need different CPUs and identical binaries")
    print("Throttle events", *(m["cgroup_delta"]["nr_throttled"] for m in (a, b)))
    summarize((".",))


if __name__ == "__main__":
    main()
