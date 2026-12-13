"""A full read includes the input handle, parse, first read and message drop."""
import argparse
import calls
import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-share-20261213"))
import compare as shared
from summary import compare, load

# Timed individual reads use 16 IDs in handles.rs. Batch names carry the size.
shared.READS = ("sharesingle", "shareeight", "slicesingle", "sliceeight")
FULL = dict(shared.CASES)
PROBES = dict(inputsingle16=100000, parsesingle16=20000, parseeight16=20000,
              firstsingle16=4096, firsteight16=4096)
shared.CASES = FULL | PROBES


def report():
    rows = [compare(".", capture) for capture in ("paired", "long")]
    print("Block median ratios (CPU, elapsed), faster linked Prost per block")
    print("case                 Prost/base       Prost/trial       base/trial      Prost drift")
    for label, cases in (("full reads", FULL), ("diagnostics only", PROBES)):
        print(label)
        for name in cases:
            for capture in rows:
                print(f"{name:18}", *(f"{x:7.4f} {y:7.4f}" for x, y in capture["./" + name]))
    for index, label in enumerate(("base", "trial")):
        at_goal = [k for k in FULL if all(min(c["./" + k][index]) >= 3 for c in rows)]
        lost = [k for k in FULL if all(min(c["./" + k][index]) < 1 for c in rows)]
        print(label, "full reads", len(FULL), "at 3x", len(at_goal), "below parity", len(lost), *lost)
    slow = [k for k in FULL if all(min(c["./" + k][2]) < 1 / 1.01 for c in rows)]
    print("Full reads slower by over 1% twice", len(slow), *slow)
    print("Full Prost controls shifting over 2% per capture",
          *[sum(any(abs(t - 1) > 0.02 for t in c["./" + k][3]) for k in FULL) for c in rows])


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
    calls.report(a)
    print("Throttle events", a["cgroup_delta"]["nr_throttled"], b["cgroup_delta"]["nr_throttled"])
    report()


if __name__ == "__main__":
    main()
