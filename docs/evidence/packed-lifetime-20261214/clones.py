"""Check generated packed-field clones and adjacent operations against Prost."""
import argparse
import json
import os
import re
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import summarize

# copyread measures a clone after reading. The source is outside the window.
WARM = dict(copyread1=80000, copyread4=80000, copyread16=80000, copyread256=40000,
            copyshareread1=80000, copyshareread16=80000, copyedited1=80000,
            copyedited16=80000, copyrpcread1=50000, copyrpcshareread1=50000)
COLD = dict(copycold0=240000, copycold1=80000, copysharecold16=80000, copyrpccold1=50000)
OTHER = dict(copyforward1=50000, copyfirst1=35000, copycached1=120000,
             readones1=70000, sharesingle16=35000, cachedblend16=120000, appendblend16=20000)
shared.CASES = WARM | COLD | OTHER
shared.READS = tuple(re.sub(r"(\d+)$", r"_\1", key) for key in shared.CASES)


def controls(cpus, builds, *, extra=False):
    measure = shared.measure
    measure.PEERS = ("pbrs",)
    include = ("copycold1", "copyrpccold1", "readones1", "copysharecold16",
               "copyread1", "copyshareread1", "cachedblend16")
    if extra:
        include = tuple(OTHER)
    measure.CASES = {k: n * 5 for k, n in shared.CASES.items() if k in include}
    measure.MODES = {"cpu": 24}
    for cpu, meta in zip(cpus, builds, strict=True):
        stem = ("adjacent" if extra else "check") + str(meta["cpu"])
        path = Path(stem + ".csv")
        if cpu is not None:
            os.sched_setaffinity(0, {cpu})
            measure.capture(path, "trial")
        elif not path.exists():
            path = Path(stem + ".csv.gz")
        info = json.loads(Path(stem + ".json").read_text())
        if info["sha256"] != meta["sha256"] or info["cpu"] != meta["cpu"]:
            raise ValueError("controls must use the same builds and CPUs")
        print("Controls on", info["cpu"], "throttle events", info["cgroup_delta"]["nr_throttled"])
        measure.report(path)


def batches(name):
    # The two rejected experiments only need their batch data to replay
    # the decisions. Use the same checks as the complete comparison.
    measure = shared.measure
    repeat = name == "long"
    measure.CASES = {k: v * (4 if repeat else 1) for k, v in shared.CASES.items()}
    measure.MODES = {"cpu": 16} if repeat else {"cpu": 16, "ir": 2, "alloc": 2}
    measure.report(Path(name + ".csv.gz"))
    return json.loads(Path(name + ".json").read_text())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    group.add_argument("--results", type=Path, default=HERE)
    group.add_argument("--rejected", choices=("initial", "boxed"), help="replay a rejected build")
    args = parser.parse_args()
    first, second = None, args.capture
    if args.rejected:
        os.chdir(HERE / args.rejected)
    elif second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different allowed CPU")
    if args.rejected:
        a, b = batches("paired"), batches("long")
    else:
        a = shared.process("paired", first)
        b = shared.process("long", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("repeat on another CPU with identical builds")
    print("Throttle events", *(x["cgroup_delta"]["nr_throttled"] for x in (a, b)))
    summarize((".",))
    controls((first, second), (a, b))
    if not args.rejected:
        controls((first, second), (a, b), extra=True)


if __name__ == "__main__":
    main()
