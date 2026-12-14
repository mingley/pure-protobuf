"""Compare first and cached access to packed IDs on the PK-04an protocol."""
import argparse
import os
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-sparse-input-20261214"))
import compare_runs as study

# Rpc32 suffixes count IDs, apart from fullsend (empty runs). Batch suffixes count bytes.
study.CASES = dict(
    read1=48000, shareread1=36000, read4=48000, shareread4=36000,
    read0=48000, scalarread0=48000, parse1=48000, read2=48000, read16=32000,
    read256=6000, cached1=150000, sharecached1=150000, cached4=150000, cached16=100000,
    cached256=14000, forward1=24000, edit1=24000, readsend1=24000, readedit1=24000,
    cycle1=16000, sharecycle1=16000, cycle4=16000, cycle16=16000, clone1=48000,
    mixed16=8000, sharemixed16=8000, split256=4000, sharesplit256=4000, fullread1=5000,
    fullforward16=5500, fulledit16=5000, fullsharecycle16=5000, fullsend1=6000,
    batchread128=12000, batchread65536=256, batchwideread65536=256, batchclone65536=384,
    batchcycle65536=144, batchwidecycle65536=144, batchedit65536=192,
)
study.READS = tuple(re.sub(r"(\d+)$", r"_\1", k) for k in study.CASES)
study.tails.N = 64


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", choices=study.tails.BUILDS)
    mode.add_argument("--work", action="store_true")
    mode.add_argument("--capture", type=int, metavar="SECOND_CPU")
    mode.add_argument("--results", type=Path)
    args = parser.parse_args()
    if args.profile:
        return study.profile(args.profile)
    if args.work:
        return study.compare()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results or HERE / "first")
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a second available CPU")
    hashes = study.compare()
    a = study.timings("paired", first, hashes)
    b = study.timings("long", second, hashes)
    if a["cpu"] == b["cpu"]:
        raise ValueError("expected two CPUs")
    print("Throttle events", *(m["cgroup_delta"]["nr_throttled"] for m in (a, b)))
    study.summarize((".",))


if __name__ == "__main__":
    main()
