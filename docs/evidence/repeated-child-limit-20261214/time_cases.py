"""Pin each four-way block to one CPU and reverse the next block."""
from pathlib import Path
from random import Random
import json
import subprocess
import sys

from screen import BUILDS, binaries, command

CASES = [
    ("sharehighafter", 5, op) for op in ("parse", "read", "write", "both")
] + [
    ("sharelowafter", 5, "parse"),
    ("sharehighafter", 6, "parse"),
    ("sharehighafter", 127, "both"),
    ("sharehighafter", 129, "parse"),
    ("sharehighonly", 256, "parse"),
    ("sharehighsplit", 32, "parse"),
]


def iterations(case):
    return 4096 if case[1] >= 32 else 32768


def throttle_count():
    fields = Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines()
    return int(dict(line.split() for line in fields)["nr_throttled"])


def capture(cpus):
    assert len(cpus) == len(set(cpus)) == 2
    rng = Random(4128)
    hashes = binaries()
    before = throttle_count()
    rows = []
    for cpu in cpus:
        for case in CASES:
            count = iterations(case)
            order = list(BUILDS)
            for block in range(8):
                if block % 2:
                    order.reverse()
                else:
                    rng.shuffle(order)
                for build in order:
                    cmd = ["taskset", "-c", str(cpu), *command(build, case, "time", count)]
                    cpu_ns, wall_ns, a, b = subprocess.check_output(cmd, text=True).strip().split(",")
                    assert a == b == ""
                    rows.append([cpu, *case, block, build, int(cpu_ns), int(wall_ns)])
    tails = []
    for cpu in cpus:
        for op in ("read", "write"):
            for build in BUILDS:
                case = ("sharehighafter", 5, op)
                cmd = ["taskset", "-c", str(cpu), *command(build, case, "time", 4096), "tails"]
                values = list(map(int, subprocess.check_output(cmd, text=True).splitlines()))
                tails.append([cpu, op, build, values])
    return {"sha256": hashes, "cpus": cpus, "throttles": throttle_count() - before, "rows": rows, "tails": tails}


if __name__ == "__main__":
    print(json.dumps(capture(list(map(int, sys.argv[1:]))), separators=(",", ":")))
