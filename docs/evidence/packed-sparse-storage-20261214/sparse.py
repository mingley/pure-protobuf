"""Compare sparse generated accessors against the unchanged generator and Prost."""
import argparse
import json
import os
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import summarize

# A suffix is the number of initial or assigned IDs, never the number of messages.
TARGET = dict(set0=150000, setcopy0=90000, scalarclear0=70000)
SET = dict(set1=80000, set16=70000, setcopy1=35000, clear16=35000, fullclear16=8000)
INPUTS = dict(read0=180000, scalarread0=120000, read1=60000, read16=40000, fullread16=10000,
              clone1=90000, warm1=80000, fullwarm16=20000, edit1=35000, fulledit16=8000,
              forward1=35000, fullforward16=8000, cached16=65000, fullcached16=16000,
              cycle1=32000, sharecycle16=20000, fullsharecycle16=6500)
shared.CASES = TARGET | SET | INPUTS
shared.READS = tuple(re.sub(r"(\d+)$", r"_\1", key) for key in shared.CASES)
shared.tails.N = 512


def check_sizes(inline):
    for build in shared.tails.BUILDS:
        sizes = json.loads(Path(build + "-sizes.json").read_text())
        expected = [24, 40 if inline and build == "trial" else 32, 24, 240]
        if sizes != expected:
            raise ValueError(f"unexpected x86-64 layout for {build}: {sizes}")
        print(build, "pbrs Ids32/Rpc32, Prost Ids32/Rpc32 bytes", *sizes)


def controls(builds, capture):
    measure = shared.measure
    measure.PEERS = ("pbrs",)
    measure.CASES = {k: n * 5 for k, n in (TARGET | SET).items()}
    measure.MODES = {"cpu": 24}
    for meta in builds:
        cpu = meta["cpu"]
        stem = Path("controls" + str(cpu))
        path = stem.with_suffix(".csv")
        if capture:
            os.sched_setaffinity(0, {cpu})
            measure.capture(path, "trial")
        elif not path.exists():
            path = stem.with_suffix(".csv.gz")
        saved = json.loads(stem.with_suffix(".json").read_text())
        if saved["cpu"] != cpu or saved["sha256"] != meta["sha256"]:
            raise ValueError("controls require the same builds and CPU")
        print("Controls CPU", cpu, "throttle events", saved["cgroup_delta"]["nr_throttled"])
        measure.report(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    group.add_argument("--results", type=Path)
    parser.add_argument("--inline", action="store_true", help="measure the separate layout experiment")
    args = parser.parse_args()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results or (HERE / "inline" if args.inline else HERE))
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose another available CPU")
    check_sizes(args.inline)
    a = shared.process("paired", first)
    b = shared.process("long", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("need distinct CPUs and identical binaries")
    print("Throttle events", *(x["cgroup_delta"]["nr_throttled"] for x in (a, b)))
    summarize((".",))
    if not args.inline:
        controls((a, b), first is not None)


if __name__ == "__main__":
    main()
