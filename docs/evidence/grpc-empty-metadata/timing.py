"""Interleave stock and candidate metadata consumers on one CPU."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess

from counts import OPERATIONS

N = dict(new=2_000_000, clone=1_000_000, request=800_000, response=800_000,
         is_empty=4_000_000, present=2_000_000, empty_get=1_000_000,
         get=500_000, binary=200_000, mixed=400_000, reserved=800_000)
ARMS = ("base", "trial")
BLOCKS = 24


def schedule():
    for block in range(BLOCKS):
        cases = list(enumerate(OPERATIONS))
        random.Random(379 + block).shuffle(cases)
        for i, case in cases:
            yield block, case, N.get(case, 100_000), ARMS[::1 if (i + block) % 2 else -1]


def cpu():
    return dict((k, int(v)) for k, v in map(str.split, Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines()))


def capture(path):
    mask = os.sched_getaffinity(0)
    if len(mask) != 1:
        raise ValueError("pin to one CPU")
    def hashes():
        return {arm: sha256(Path(arm + ".time").read_bytes()).hexdigest() for arm in ARMS}
    data = dict(cpu=next(iter(mask)), hashes=hashes(), rows=[], start=cpu())
    for block, name, n, order in schedule():
        pair = {}
        for arm in order:
            out = subprocess.check_output(["./"+arm+".time", name, str(n)], text=True)
            requests, size, process, wall, md, resp = map(int, out.split())
            if (requests, size, md, resp) != (0, 0, 32, 312):
                raise ValueError("unexpected build or layout")
            pair[arm] = [process, wall]
        data["rows"].append([block, name, n, pair])
    data["end"] = cpu()
    if hashes() != data["hashes"]:
        raise ValueError("executable changed")
    with path.open("x") as f:
        json.dump(data, f, separators=(",", ":"))
        f.write("\n")


def report(path):
    data = json.loads(path.read_text())
    counts = {arm: json.loads((path.parent / (arm+".json")).read_text()) for arm in ARMS}
    print("CPU", data["cpu"], "throttles", data["end"]["nr_throttled"] - data["start"]["nr_throttled"])
    if set(data["hashes"]) != set(ARMS) or len(set(data["hashes"].values())) != 2:
        raise ValueError("expected distinct binaries")
    for arm in ARMS:
        c = counts[arm]
        if c["arm"] != arm or c["time"] != data["hashes"][arm] or tuple(c["rows"]) != OPERATIONS:
            raise ValueError("profile mismatch")
        if len(c["alloc"]) != 64 or c["alloc"] in data["hashes"].values():
            raise ValueError("missing allocation build")
    for (block, op, n, pair), expected in zip(data["rows"], schedule(), strict=True):
        if (block, op, n, tuple(pair)) != expected:
            raise ValueError("schedule")
        for times in pair.values():
            if len(times) != 2 or any(type(t) is not int or t <= 0 for t in times):
                raise ValueError("missing times")
    print("operation, instructions / requests / bytes, CPU ns, paired CPU and wall change, CPU wins")
    for op in OPERATIONS:
        def profile(arm):
            r = counts[arm]["rows"][op]
            low, high = r["instructions"]
            if not 0 < low < high or (r["metadata"], r["response"]) != (32, 312):
                raise ValueError("invalid count")
            if not 0 <= r["requests"] <= r["bytes"]:
                raise ValueError("invalid allocation totals")
            return [(high-low)/1000, r["requests"]/1000, r["bytes"]/1000]
        def times(arm, metric):
            return [v[arm][metric]/n for _, name, n, v in data["rows"] if name == op]
        def paired(metric):
            return [b/a for a,b in zip(*(times(arm, metric) for arm in ARMS))]
        print(f"{op:12}", *[profile(arm) for arm in ARMS],
              *[round(median(times(arm, 0)), 2) for arm in ARMS],
              *[f"{median(paired(i))-1:+.2%}" for i in (0,1)], sum(x < 1 for x in paired(0)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.capture:
        capture(args.path)
    report(args.path)
