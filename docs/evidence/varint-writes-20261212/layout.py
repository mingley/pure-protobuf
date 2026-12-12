"""Check the x86-64 size loop at four text section placements."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from statistics import median
from subprocess import check_output

OFFSETS = [0, 16, 32, 48]
VALUES = [127, 2097151, -1]


def inspect(offset):
    exe = Path(f"size-{offset}")
    text = check_output(["objdump", "-dC", exe], text=True)
    body = text.split("<layout::update_and_size>:\n")[1].split("\n\n")[0].splitlines()
    start, = [i for i, line in enumerate(body) if "shr" in line and "$0x7," in line]
    address = int(body[start].split(":")[0], 16)
    loop = bytes.fromhex(" ".join(line.split("\t")[1] for line in body[start:start + 5]))
    return dict(address=address, loop=loop.hex(), binary=sha256(exe.read_bytes()).hexdigest())


def blocks(cpus):
    if len(cpus) != 3:
        raise ValueError("expected three CPUs")
    for cpu in cpus:
        for i in range(4):
            for value in VALUES:
                for offset in OFFSETS[i:] + OFFSETS[:i]:
                    yield cpu, value, offset


def capture():
    builds = [inspect(o) for o in OFFSETS]
    rows = []
    for cpu, value, offset in blocks(sorted(os.sched_getaffinity(0))[-3:]):
        os.sched_setaffinity(0, {cpu})
        elapsed = int(check_output([f"./size-{offset}", str(value)]))
        rows.append([cpu, value, offset, elapsed])
    return dict(builds=builds, rows=rows)


def report(data):
    builds, rows = data["builds"], data["rows"]
    if len(builds) != 4 or len({b["loop"] for b in builds}) != 1:
        raise ValueError("different instruction bytes")
    if {b["address"] % 64 for b in builds} != set(OFFSETS):
        raise ValueError("missing loop placement")
    cpus = sorted({r[0] for r in rows})
    for row, case in zip(rows, blocks(cpus), strict=True):
        if row[:3] != list(case) or row[3] <= 0:
            raise ValueError("invalid order or sample")
    print("Address, address mod 64, median wall ns for 1, 3 and 10 bytes")
    for o, build in zip(OFFSETS, builds):
        times = [median(t / 4_000_000 for _, v, k, t in rows if v == n and k == o)
                 for n in VALUES]
        print(hex(build["address"]), build["address"] % 64, *(f"{t:.2f}" for t in times))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("layout.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(Path(__file__).with_suffix(".json").read_text())
    report(data)
