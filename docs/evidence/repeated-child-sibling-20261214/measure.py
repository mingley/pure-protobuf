"""Measure the generated field consumers. Start in the directory made by build.sh."""
import hashlib
import json
import runpy
import sys
from random import Random
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

parent = Path(__file__).resolve().parent.parent
base = runpy.run_path(str(parent / "repeated-child-limit-20261214" / "screen.py"))
BUILDS = ("current", "sibling", "borrow", "combined", "inline", "prost")
TRIALS = ("sibling", "inline")
CASES = list(dict.fromkeys(base["CASES"] + [
    (owner + field + suffix, 5, op)
    for owner in ("share", "slice") for field in ("low", "high")
    for suffix in ("after", "double", "sixteen", "wideafter", "widesixteen", "largeafter")
    for op in ("parse", "both")
] + [("sharehighafter", n, "parse") for n in (1, 2, 3, 8, 32)]))
base["PROFILE"].update({
    ("sharehigh" + suffix, 5, op)
    for suffix in ("after", "double", "sixteen", "wideafter", "widesixteen")
    for op in ("parse", "both")
})


def screen(build):
    profile = "current" if build == "prost" else build
    hashes = {ext: hashlib.sha256(Path(profile, "field." + ext).read_bytes()).hexdigest()
              for ext in ("alloc", "time")}
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(base["measure"], [(build, case) for case in CASES]))
    return {"sha256": hashes, "rows": {f"{m}{n} {op}": value
                                     for (m, n, op), value in zip(CASES, results, strict=True)}}


TIMED = [
    ("sharehighafter", 5, op) for op in ("parse", "read", "write", "both")
] + [
    ("sharehigh" + suffix, 5, op)
    for suffix in ("double", "sixteen", "wideafter", "widesixteen")
    for op in ("parse", "both")
] + [
    ("sharehighafter", n, "parse") for n in (1, 4, 6, 129)
] + [
    ("sharelowafter", 5, "parse"), ("sharehighonly", 256, "parse"),
    ("sharehighafter", 127, "both"), ("slicehighafter", 5, "parse"),
    ("sharehighlargeafter", 5, "parse"),
]


def throttles():
    return int(dict(row.split() for row in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"])


def collect(cpus, seed, trial):
    builds = ("current", trial, "prost")
    hashes = {b: hashlib.sha256(Path(b, "field.time").read_bytes()).hexdigest() for b in builds[:2]}
    rng = Random(seed)
    before = throttles()
    rows = []
    tails = []
    for cpu in cpus:
        for case in TIMED:
            count = 4096 if case[1] >= 32 else 32768
            order = list(builds)
            for block in range(8):
                if block % 2:
                    order.reverse()
                else:
                    rng.shuffle(order)
                for build in order:
                    cmd = ["taskset", "-c", str(cpu), *base["command"](build, case, "time", count)]
                    cpu_ns, wall_ns, a, b = subprocess.check_output(cmd, text=True).strip().split(",")
                    assert a == b == ""
                    rows.append([cpu, *case, block, build, count, int(cpu_ns), int(wall_ns)])
        for op in ("read", "write"):
            for build in builds:
                args = base["command"](build, ("sharehighafter", 5, op), "time", 4096)
                values = subprocess.check_output(["taskset", "-c", str(cpu), *args, "tails"], text=True)
                tails.append([cpu, op, build, list(map(int, values.splitlines()))])
    return {"seed": seed, "sha256": hashes, "cpus": cpus, "throttles": throttles() - before,
            "rows": rows, "tails": tails}


def capture(cpus):
    return {
        "allocations": {name: screen(name) for name in BUILDS},
        "timing": {trial: [collect(cpus, seed, trial) for seed in (4133, 4134)] for trial in TRIALS},
    }


if __name__ == "__main__":
    a, b = map(int, sys.argv[1:])
    if a == b:
        raise SystemExit("Choose two different CPU IDs.")
    print(json.dumps(capture([a, b]), separators=(",", ":")))
