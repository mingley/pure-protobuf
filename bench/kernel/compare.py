"""Compare owned operations. Process CPU includes destruction of each result."""

import csv
import itertools
import os
import random
import re
import subprocess
import sys
from hashlib import shake_256
from pathlib import Path
from statistics import median

OPERATIONS = ("parse", "clone", "scan", "parse_scan", "clone_scan", "encode")


def field(tag, payload):
    n = len(payload)
    length = bytearray()
    while n >= 128:
        length.append(128 | (n & 127))
        n >>= 7
    return bytes([tag]) + length + bytes([n]) + payload


def cases():
    values = [shake_256(i.to_bytes(4, "little")).digest(8) for i in range(1024)]
    yield "empty", [], [], b""
    for n in (1, 4, 8, 256, 1024):
        yield f"unique{n}", values[:n], [], b""
    yield "empty1024", [b""] * 1024, [], b""
    yield "same1024", [values[0]] * 1024, [], b""
    yield "pairs1024", [v for v in values[:512] for _ in range(2)], [], b""
    yield "sentinel1024", [b"<" + v[1:-1] + b">" for v in values], [], b""
    yield "split1024", [v if i % 8 != 7 else b"" for i, v in enumerate(values)], [], b""
    yield "long32", [shake_256(v).digest(512) for v in values[:32]], [], b""
    draws = shake_256(b"UK-07x draws").digest(1024)
    for n in (4, 16, 32):
        yield f"draw{n}", [values[i % n] for i in draws], [], b""
    yield "labels16", [], [f"λ{i % 16:06d}".encode() for i in draws], b""
    for n in (8, 1024):
        yield f"alternate{n}", values[:n], [f"λ{i:06d}".encode() for i in range(n)], b""
    for n in (8, 4096):
        yield f"single{n}", [], [], shake_256(b"single").digest(n)


def prepare(name, values, labels, single):
    a = [field(10, v) for v in values]
    b = [field(18, v) for v in labels]
    canonical = b"".join(a + b) + (field(26, single) if single else b"")
    # Field order may change on serialization. Order within each list must hold.
    wire = b"".join(x + y for x, y in zip(a, b, strict=True)) if a and b else canonical
    Path(name).write_bytes(wire)
    Path(name + ".canonical").write_bytes(canonical)
    checksum = sum(1 + len(v) + sum(v) for v in values + labels) + len(single) + sum(single)
    n = max(2, min(512, 4096 // max(len(a) + len(b), len(wire) // 64, 1)))
    return n, checksum


def main(path):
    os.chdir(path)
    # Give C exactly the mini descriptor emitted by this version of protoc.
    source = Path("batch.u.pb.rs").read_text()
    (table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
    Path("table").write_bytes(table.encode())
    roles = (["base"] if Path("base").is_file() else []) + ["current", "upb"]
    rng = random.Random(7164)
    with open("raw.csv", "x") as raw, open("alloc.csv", "x") as counts:
        samples = csv.writer(raw, lineterminator="\n")
        alloc = csv.writer(counts, lineterminator="\n")
        samples.writerow(["case", "operation", "block", "order", "role", "batch",
                          "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
        print("Median CPU ns/op", *roles, flush=True)
        for case in cases():
            name = case[0]
            n, checksum = prepare(*case)
            for op in OPERATIONS:
                args = [op, name, name + ".canonical", str(n), str(checksum)]
                for role in roles:
                    calls, size = subprocess.check_output(["./" + role + "-alloc", *args]).split()
                    alloc.writerow([name, op, role, n, int(calls), int(size)])
                times = {role: [] for role in roles}
                orders = list(itertools.permutations(roles))
                orders *= 6 // len(orders)
                rng.shuffle(orders)
                for block, order in enumerate(orders):
                    for role in order:
                        output = subprocess.check_output(["./" + role, *args])
                        cpu, p50, p99 = map(int, output.split())
                        times[role].append(cpu / (256 * n))
                        samples.writerow([name, op, block, "-".join(order), role, n, cpu, p50, p99])
                print(f"{name:14} {op:10}", *(f"{median(t):8.1f}" for t in times.values()), flush=True)


if __name__ == "__main__":
    main(sys.argv[1])
