"""Compare owned operations. Process CPU includes destruction of each result."""

import csv
import os
import random
import re
import subprocess
import sys
from hashlib import shake_256
from pathlib import Path
from statistics import median

NEWER = ("upb-35", "upb-36", "upb-main", "upb-reuse")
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
    varied = [shake_256(v).digest((i + 1) % 18) for i, v in enumerate(values)]
    varied[511] = shake_256(b"outlier").digest(128)
    yield "varied1024", varied, [], b""
    yield "interleaved1024", varied, [b"x" * (i % 18) for i in range(1024)], b""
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
    if a:
        Path(name + ".edited").write_bytes(field(10, b"") + canonical[len(a[0]):])
    checksum = sum(1 + len(v) + sum(v) for v in values + labels) + len(single) + sum(single)
    n = max(2, min(512, 4096 // max(len(a) + len(b), len(wire) // 64, 1)))
    return n, checksum


def record_inputs():
    fixtures = Path(__file__).resolve().parents[1] / "corpora" / "payloads"
    for corpus, schemas in (("google-messages", ("gm1_proto2", "gm1_proto3", "gm2")),
                            ("grpc-testing", ("request", "response"))):
        for schema in schemas:
            for tier in ("tiny", "typical"):
                path = fixtures / corpus / schema / f"{tier}.bin"
                n = max(8, min(512, 32768 // path.stat().st_size))
                for op in ("parse", "clone", "parse_read", "clone_read", "parse_eq",
                           "clone_eq", "parse_tree", "clone_tree", "encode_tree",
                           "parse_view", "clone_view", "encode", "forward",
                           "edit", "edit_child", "edit_all"):
                    yield f"{schema}_{tier}", op, n, [schema, op, str(path), str(n)]


def batch_operations(case):
    return (*OPERATIONS, "parse_edit") if case[1] else OPERATIONS


def batch_inputs():
    for case in cases():
        name = case[0]
        n, checksum = prepare(*case)
        for op in batch_operations(case):
            args = [op, name, name + ".canonical", str(n), str(checksum)]
            if op == "parse_edit":
                args.append(name + ".edited")
            yield name, op, n, args


def run_binary(path, args):
    # Keep the argument allocation in the same size class across executables.
    # For very short decodes, changing argv[0] can change allocator reuse.
    return subprocess.check_output(["kernel-bench", *args], executable=path)


def orders(roles, rng):
    """Give every build each position twice and reverse the neighbor order."""
    first = rng.sample(roles, len(roles))
    rotations = [first[i:] + first[:i] for i in range(len(first))]
    blocks = rotations + [row[::-1] for row in rotations]
    rng.shuffle(blocks)
    return blocks


def measure(inputs, prefix, samples, alloc):
    base = ["base"] if Path(prefix + "base").is_file() else []
    # Newer releases built by peers.sh replace the build without a fast parser.
    newer = [role for role in NEWER if Path(role).is_file()]
    roles = [*base, "current", *(newer or ["upb"]), "upb-fast", "google"]
    rng = random.Random(7164)
    binaries = {role: "./" + ("" if role.startswith("upb") else prefix) + role for role in roles}
    print("Median CPU ns/op", *roles, flush=True)
    for name, op, n, args in inputs:
        for role in roles:
            # The Rust allocator cannot account for Google's C arena.
            if role == "google":
                continue
            calls, size = map(int, run_binary(binaries[role] + "-alloc", args).split())
            alloc.writerow([name, op, role, n, calls, size])
        times = {role: [] for role in roles}
        for block, order in enumerate(orders(roles, rng)):
            for role in order:
                output = run_binary(binaries[role], args)
                cpu, p50, p99 = map(int, output.split())
                times[role].append(cpu / (256 * n))
                samples.writerow([name, op, block, "/".join(order), role, n, cpu, p50, p99])
        print(f"{name:18} {op:10}", *(f"{median(t):8.1f}" for t in times.values()), flush=True)


def main(path):
    os.chdir(path)
    # Give C exactly the mini descriptor emitted by this version of protoc.
    source = Path("protos/batch.u.pb.rs").read_text()
    (table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
    Path("table").write_bytes(table.encode())
    with open("raw.csv", "x") as raw, open("alloc.csv", "x") as counts:
        samples = csv.writer(raw, lineterminator="\n")
        alloc = csv.writer(counts, lineterminator="\n")
        samples.writerow(["case", "operation", "block", "order", "role", "batch",
                          "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
        measure(batch_inputs(), "", samples, alloc)
        measure(record_inputs(), "records-", samples, alloc)


if __name__ == "__main__":
    main(sys.argv[1])
