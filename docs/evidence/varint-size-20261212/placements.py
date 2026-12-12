"""Time the generated size check with four linker placements on both builds."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
from statistics import median
from subprocess import check_output
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "varint-writes-20261212"))
from layout import blocks, OFFSETS, VALUES

BUILDS = ("base", "candidate")


def executable(build, offset):
    return Path(build) / f"size-{offset}"


def fingerprint(build, offset):
    exe = executable(build, offset)
    text = check_output(["objdump", "-dC", exe], text=True)
    lines = text.split("<layout::update_and_size>:\n")[1].split("\n\n")[0].splitlines()
    shifts = [line for line in lines if "shr" in line and "$0x7," in line]
    scans = [line for line in lines if "bsr" in line or "lzcnt" in line]
    if build == "base" and not scans:
        instruction, = shifts
    elif build == "candidate" and not shifts:
        instruction, = scans
    else:
        raise ValueError("inspect the generated size routine for this toolchain")
    return [offset, int(instruction.split(":")[0], 16), sha256(exe.read_bytes()).hexdigest()]


def cases(cpus):
    for i, (cpu, value, offset) in enumerate(blocks(cpus)):
        # Alternate sides for each value and offset over the four rotations.
        order = BUILDS if i % 2 == 0 else BUILDS[::-1]
        yield cpu, value, offset, order


def capture():
    builds = {p: [fingerprint(p, o) for o in OFFSETS] for p in BUILDS}
    rows = []
    for cpu, value, offset, order in cases(sorted(os.sched_getaffinity(0))[-3:]):
        os.sched_setaffinity(0, {cpu})
        times = {p: int(check_output([executable(p, offset), str(value)])) for p in order}
        rows.append([cpu, value, offset, times])
    if builds != {p: [fingerprint(p, o) for o in OFFSETS] for p in BUILDS}:
        raise ValueError("executables changed during capture")
    return dict(builds=builds, rows=rows)


def report(data):
    builds, rows = data["builds"], data["rows"]
    for p in BUILDS:
        table = builds[p]
        if [o for o, _, _ in table] != OFFSETS or len({a % 64 for _, a, _ in table}) != 4:
            raise ValueError("missing placements")
        if any(not re.fullmatch("[0-9a-f]{64}", h) for _, _, h in table):
            raise ValueError("invalid binary fingerprint")
        print(p, "instruction addresses", *(hex(a) for _, a, _ in table))
    cpus = sorted({r[0] for r in rows})
    for row, (cpu, value, offset, order) in zip(rows, cases(cpus), strict=True):
        if row[:3] != [cpu, value, offset] or tuple(row[3]) != order or min(row[3].values()) <= 0:
            raise ValueError("invalid order or sample")
    print("Value, linker offset, wall ns per update and size check, candidate wins")
    for value in VALUES:
        for offset in OFFSETS:
            sample = [t for _, v, o, t in rows if v == value and o == offset]
            ns = [median(t[p] / 4_000_000 for t in sample) for p in BUILDS]
            print(value, offset, *(f"{t:.2f}" for t in ns),
                  sum(t["base"] > t["candidate"] for t in sample), "of", len(sample))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("placements.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(Path(__file__).with_name("placements.json").read_text())
    report(data)
