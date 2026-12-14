"""Check live owners and compare generated int32 clones across two CPU captures."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import summarize

WARM = dict(copyread1=80000, copyread16=80000, copyshareread1=80000,
            copyshareread16=80000, copyrpcread1=50000, copyrpcshareread1=50000)
NEXT = dict(copyshareget1=80000, copyshareoutput1=40000, copysharetwice1=30000, copyshareedit1=30000)
CYCLE = dict(copycycle1=35000, copysharecycle1=35000, copysharecycle16=25000, copyrpcsharecycle1=20000)
CONTROLS = dict(copycold0=240000, copycold1=80000, copysharecold16=80000,
                copyrpccold1=50000, copyedited1=80000, copyfirst1=35000, copycached1=120000)
shared.CASES = WARM | NEXT | CYCLE | CONTROLS
shared.READS = tuple(re.sub(r"(\d+)$", r"_\1", key) for key in shared.CASES)
# Owner still live after parsing a frame of this size, a view into a larger
# allocation, or a 64 KiB frame with this many one-byte IDs.
LIVE = {"frame 1024": True, "frame 1025": False, "frame 65536": False,
        "view 65536": True, "run 4095": False, "run 4096": True}


def owners(capture, hashes):
    path = Path("owners.json")
    builds = shared.tails.BUILDS
    if capture:
        obs = {b: {k: json.loads(subprocess.check_output(["./" + b + ".time", "hold", *k.split(), "1"]))
                   for k in LIVE} for b in builds}
        with path.open("x") as f:
            json.dump({"sha256": hashes, "live": obs}, f, indent=2)
            f.write("\n")
    data = json.loads(path.read_text())
    expected = {b: {k: [[parsed, parsed and (b == "base" or cold)] for cold in (True, False, False)]
                    for k, parsed in LIVE.items()} for b in builds}
    if data["sha256"] != hashes or data["live"] != expected or any(
            type(x) is not bool for b in builds for pairs in data["live"][b].values()
            for pair in pairs for x in pair):
        raise ValueError("unexpected frame ownership or different builds")
    if not capture:
        print("After parse and after source drop (unread, read, serialized)", data["live"])


def screen(path):
    """Replay the smaller pbrs-only check used to rule out a slower unread clone."""
    measure = shared.measure
    measure.PEERS = ("pbrs",)
    include = {"copyread1", "copyshareread1", "copyedited1", "copycold1",
               "copysharecold16", "copyrpccold1", "copyshareoutput1"}
    measure.CASES = {k: n * 3 for k, n in shared.CASES.items() if k in include}
    measure.MODES = {"cpu": 14, "ir": 2, "alloc": 2}
    if path is None:
        path = Path("pre.csv")
        measure.capture(path, "trial")
    measure.report(path)


def controls(path, cpus=None):
    """Repeat the cold controls with longer batches to check for timer variation."""
    m = shared.measure
    m.PEERS = ("pbrs",)
    include = {"copyread1", "copyshareread1", "copyedited1", "copycold1", "copysharecold16",
               "copyrpccold1", "copyfirst1", "copycached1", "copycold0"}
    m.CASES = {k: n * 6 for k, n in shared.CASES.items() if k in include}
    m.MODES = {"cpu": 24}
    hashes = json.loads(path.read_text())["sha256"]
    saved = sorted(path.parent.glob("check*.json"))
    capture = cpus is not None
    if not capture:
        cpus = sorted((json.loads(f.read_text())["cpu"] for f in saved), reverse=True)
    elif saved:
        raise ValueError("existing control capture")
    if len(set(cpus)) != 2 or len(cpus) != 2:
        raise ValueError("controls require two CPUs")
    for cpu in cpus:
        stem = path.parent / ("check" + str(cpu))
        data = stem.with_suffix(".csv")
        if capture:
            os.sched_setaffinity(0, {cpu})
            m.capture(data, "trial")
        elif not data.exists():
            data = stem.with_suffix(".csv.gz")
        meta = json.loads(stem.with_suffix(".json").read_text())
        if meta["cpu"] != cpu or meta["sha256"] != hashes:
            raise ValueError("mismatched control builds or CPUs")
        print("Controls on", cpu, "throttle events", meta["cgroup_delta"]["nr_throttled"])
        m.report(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    group.add_argument("--results", type=Path, default=HERE)
    group.add_argument("--screen", type=int, nargs="?", const=-1, metavar="REPEAT_CPU",
                       help="capture a pbrs-only check, optionally with long controls")
    group.add_argument("--rejected", type=Path, metavar="CSV", help="replay a pbrs-only check")
    args = parser.parse_args()
    if args.screen is not None or args.rejected:
        allowed = os.sched_getaffinity(0)
        if args.screen not in (None, -1) and args.screen not in allowed - {max(allowed)}:
            parser.error("choose a different allowed CPU")
        screen(args.rejected)
        if args.screen not in (None, -1):
            controls(Path("pre.json"), (max(allowed), args.screen))
        if args.rejected and list(args.rejected.parent.glob("check*.json")):
            controls(args.rejected.parent / "pre.json")
        return
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different allowed CPU")
        hashes = {p: hashlib.sha256(Path(p).read_bytes()).hexdigest()
                  for b in shared.tails.BUILDS for p in (b + ".time", b + ".alloc")}
        owners(True, hashes)
    a = shared.process("paired", first)
    b = shared.process("long", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("need distinct CPUs and identical binaries")
    owners(False, a["sha256"])
    print("Throttle events", *(x["cgroup_delta"]["nr_throttled"] for x in (a, b)))
    summarize((".",))
    controls(Path("paired.json"), (first, second) if first is not None else None)


if __name__ == "__main__":
    main()
