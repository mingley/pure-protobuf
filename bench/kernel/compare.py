"""Compare owned operations. Process CPU includes destruction of each result.

compare.py DIR [WHAT]

DIR comes from bench/kernel.sh. WHAT is `all`, the 310 cases that repeat one
message (raw.csv and alloc.csv), or `corpus`, the work on 1,000 different
messages (corpus.csv and held.csv). It does both by default.
"""

import csv
import os
import random
import re
import subprocess
import sys
from hashlib import shake_256
from pathlib import Path
from statistics import median

OPERATIONS = ("parse", "clone", "scan", "parse_scan", "clone_scan", "encode")
NEWER = ("upb-35", "upb-36", "upb-main", "upb-reuse")
C_BUILDS = ("upb", "upb-fast", *NEWER)
SCHEMAS = {"google-messages": ("gm1_proto2", "gm1_proto3", "gm2"), "grpc-testing": ("request", "response")}
CORPUS = 1000
# Fields that a message must have, and children whose fields vary too.
REQUIRED = {"gm1_proto2": (1, 2, 3)}
CHILDREN = {"gm1_proto2": (15,), "gm1_proto3": (15,), "request": (3, 7), "response": (1,)}


def varint(n):
    out = bytearray()
    while n >= 128:
        out.append(128 | (n & 127))
        n >>= 7
    return bytes([*out, n])


def field(tag, payload):
    return varint(tag) + varint(len(payload)) + payload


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


def fixtures():
    root = Path(__file__).resolve().parents[1] / "corpora" / "payloads"
    for corpus, schemas in SCHEMAS.items():
        for schema in schemas:
            for tier in ("tiny", "typical"):
                yield schema, tier, root / corpus / schema / f"{tier}.bin"


def record_inputs():
    for schema, tier, path in fixtures():
        n = max(8, min(512, 32768 // path.stat().st_size))
        for op in ("parse", "clone", "parse_read", "clone_read", "parse_eq",
                   "clone_eq", "parse_tree", "clone_tree", "encode_tree",
                   "parse_view", "clone_view", "encode", "forward",
                   "edit", "edit_child", "edit_all"):
            yield f"{schema}_{tier}", op, n, [schema, op, str(path), str(n)]


def split(wire):
    """Yield the number, wire type, value and bytes of each field."""
    at = 0

    def number():
        nonlocal at
        value = shift = 0
        while True:
            byte = wire[at]
            at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    while at < len(wire):
        start = at
        tag = number()
        kind, value = tag & 7, None
        if kind == 0:
            value = number()
        elif kind == 2:
            size = number()
            at += size
            value = wire[at - size:at]
        elif kind == 3:
            # Skip to the end tag of the group.
            end = varint(tag + 1)
            inner = split(wire[at:])
            while (part := next(inner))[1] != 4:
                at += len(part[3])
            at += len(end)
        elif kind != 4:
            at += 8 if kind == 1 else 4
        yield tag >> 3, kind, value, wire[start:at]


def vary(wire, rng, required=(), children=None):
    """Drop some fields of a message, and change numbers and lengths in others.

    Binary data can be a message, so it stays whole except in the children,
    which have only numbers, text and bytes.
    """
    out = []
    for number, kind, value, whole in split(wire):
        if number not in required and rng.random() < .25:
            continue
        if number in (children or ()):
            whole = field(number << 3 | 2, vary(value, rng))
        elif kind == 0 and 1 < value < 1 << 31:
            whole = varint(number << 3) + varint(rng.randrange(2, 1 << rng.randint(2, 31)))
        elif kind == 2 and value and (children is None or value.isascii() and value[0] >= 32):
            size = rng.randint(1, 2 * len(value) + 8)
            whole = field(number << 3 | 2, (value * (size // len(value) + 1))[:size])
        out.append(whole)
    return b"".join(out)


def corpus_operations(schema):
    return "varied", "varied_edit", "live", *(["build"] if schema == "response" else [])


def corpus_inputs():
    """Write one file of different messages for each fixture."""
    for schema, tier, path in fixtures():
        rng = random.Random(f"{schema} {tier}")
        name = f"{schema}_{tier}"
        wire = path.read_bytes()
        messages = [vary(wire, rng, REQUIRED.get(schema, ()), CHILDREN.get(schema, ())) for _ in range(CORPUS)]
        Path(name + ".corpus").write_bytes(b"".join(len(m).to_bytes(4, "little") + m for m in messages))
        for op in corpus_operations(schema):
            yield name, op, CORPUS, [schema, op, name + ".corpus", str(CORPUS)]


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


def builds(prefix="", many=False):
    """The builds in this directory and the file of each."""
    skip = set()
    # Newer releases built by peers.sh replace the build without a fast parser.
    if any(Path(role).is_file() for role in NEWER):
        skip.add("upb")
    # A single reused block cannot hold many live messages.
    if many:
        skip.add("upb-reuse")
    roles = [role for role in ("base", "current", *C_BUILDS, "google") if role not in skip]
    paths = {role: Path(("" if role in C_BUILDS else prefix) + role) for role in roles}
    return {role: f"./{path}" for role, path in paths.items() if path.is_file()}


def measure(inputs, binaries, samples):
    roles = list(binaries)
    rng = random.Random(7164)
    print("Median CPU ns/op", *roles, flush=True)
    for name, op, n, args in inputs:
        times = {role: [] for role in roles}
        for block, order in enumerate(orders(roles, rng)):
            for role in order:
                output = run_binary(binaries[role], args)
                cpu, p50, p99 = map(int, output.split())
                times[role].append(cpu / (256 * n))
                samples.writerow([name, op, block, "/".join(order), role, n, cpu, p50, p99])
        print(f"{name:18} {op:11}", *(f"{median(t):8.1f}" for t in times.values()), flush=True)


def requests(inputs, binaries, counts):
    for name, op, n, args in inputs:
        for role, path in binaries.items():
            # The Rust allocator cannot account for Google's C arena.
            if role != "google":
                counts.writerow([name, op, role, n, *run_binary(path + "-alloc", args).decode().split()])


def table(path, columns):
    rows = csv.writer(open(path, "x", buffering=1), lineterminator="\n")
    rows.writerow(columns)
    return rows


SAMPLES = ["case", "operation", "block", "order", "role", "batch", "cpu_ns", "batch_p50_ns", "batch_p99_ns"]


def main(path, what="both"):
    os.chdir(path)
    if what != "corpus":
        # Give C exactly the mini descriptor emitted by this version of protoc.
        source = Path("protos/batch.u.pb.rs").read_text()
        (descriptor,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
        Path("table").write_bytes(descriptor.encode())
        samples = table("raw.csv", SAMPLES)
        counts = table("alloc.csv", ["case", "operation", "role", "batch", "calls", "requested_bytes"])
        for inputs, prefix in ((batch_inputs, ""), (record_inputs, "records-")):
            requests(inputs(), builds(prefix), counts)
            measure(inputs(), builds(prefix), samples)
    if what != "all":
        inputs = list(corpus_inputs())
        held = table("held.csv", ["case", "role", "wire_bytes", "parsed_bytes", "edited_bytes"])
        for name, op, _, (schema, _, file, n) in inputs:
            if op != "varied":
                continue
            wire = Path(file).stat().st_size // int(n) - 4
            for role, binary in builds("records-", many=True).items():
                held.writerow([name, role, wire, *run_binary(binary, [schema, "held", file, n]).decode().split()])
        measure(inputs, builds("records-", many=True), table("corpus.csv", SAMPLES))


if __name__ == "__main__":
    main(*sys.argv[1:])
