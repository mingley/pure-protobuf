"""A full read includes the input handle, parse, first read and message drop."""
import argparse
import json
import os
from pathlib import Path
import sys
import sweep

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import compare, load

# Timed individual reads use 16 IDs in getter.rs. Batch names carry the size.
shared.READS = ("sharesingle", "slicesingle", "readreverse", "appendblend")
FULL = dict(shared.CASES)
for shape, sizes in {
    "front": (40, 41, 45, 47, 48, 49, 57, 79, 80, 81),
    "rear": (41, 45, 47, 48, 49, 57, 79, 81),
    "ones": (16, 48, 256), "pairs": (24, 256), "negative": (16, 256),
    "nine": (256,), "reverse": (16,),
}.items():
    for n in sizes:
        FULL["read" + shape + str(n)] = 4000 if n == 256 else 20000
EDITS = {f"append{op}": 16000 for op in ("blend16", "front41", "front45", "front57",
                                         "rear57", "front81", "rear81")}
CONTROLS = dict(parseblend16=20000, parseblend256=4000, cachedblend16=100000)
shared.CASES = FULL | EDITS | CONTROLS


def report():
    rows = [compare(".", capture) for capture in ("paired", "long")]
    print("CPU and elapsed median ratios against faster linked Prost per block")
    print("case                 Prost/base       Prost/trial       base/trial      Prost drift")
    for label, cases in (("full reads", FULL), ("read and push", EDITS), ("controls", CONTROLS)):
        print(label)
        for name in cases:
            for capture in rows:
                print(f"{name:18}", *(f"{x:7.4f} {y:7.4f}" for x, y in capture["./" + name]))
        for index, build in enumerate(("base", "trial")):
            won = [k for k in cases if all(min(c["./" + k][index]) >= 3 for c in rows)]
            lost = [k for k in cases if all(min(c["./" + k][index]) < 1 for c in rows)]
            print(label, build, "of", len(cases), "at 3x", len(won), "below parity", len(lost), *lost)
        slow = [k for k in cases if all(min(c["./" + k][2]) < 1 / 1.01 for c in rows)]
        print(label, "slower by over 1% twice", len(slow), *slow)
        print(label, "Prost shifts above 2% per capture",
              *[sum(any(abs(t - 1) > 0.02 for t in c["./" + k][3]) for k in cases) for c in rows])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    flags = parser.add_mutually_exclusive_group()
    flags.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    flags.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    cpus = (None, None)
    if args.capture is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        if args.capture not in allowed - {max(allowed)}:
            parser.error("choose another allowed CPU")
        cpus = (max(allowed), args.capture)
        with open("owners.json", "x") as f:
            json.dump(shared.owners(), f, indent=2)
            f.write("\n")
    probe = load("owners.json")
    wanted = {str(n): [n == 1024] * 2 for n in shared.SIZES}
    for b in shared.tails.BUILDS:
        samples = probe[b]["live"]
        if samples != wanted or any(type(x) is not bool for pair in samples.values() for x in pair):
            raise ValueError(f"owner retention changed for {b}")
    print("Live owners after parse and read in both builds", wanted)
    a = shared.process("paired", cpus[0])
    b = shared.process("long", cpus[1])
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("need the same builds on two CPUs")
    if any(probe[k]["sha256"] != a["sha256"][k + ".time"] for k in shared.tails.BUILDS):
        raise ValueError("owner probe used different executables")
    sweep.report(a)
    print("Throttle events", a["cgroup_delta"]["nr_throttled"], b["cgroup_delta"]["nr_throttled"])
    report()


if __name__ == "__main__":
    main()
