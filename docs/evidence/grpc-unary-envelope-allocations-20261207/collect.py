"""Attribute glibc allocation requests on a native or Tonic rpc-bench server (Linux x86-64)."""

import argparse
import bisect
import collections
import gzip
import hashlib
import json
import mmap
import os
from pathlib import Path
import struct
import subprocess
import tempfile


TRACE_DEPTH = 12
TRACE_SLOTS = 16384
ROW = struct.Struct(f"={TRACE_DEPTH + 1}Q")


def text(*args):
    return subprocess.check_output(args, text=True)


def symbols(binary):
    # /proc maps report file offsets. Rust PIE executable PT_LOADs can have
    # different file and ELF virtual addresses even after subtracting ASLR.
    segments = [
        parts
        for line in text("readelf", "-lW", binary).splitlines()
        if (parts := line.split()) and parts[0] == "LOAD" and "E" in parts[6:-1]
    ]
    [segment] = segments
    delta = int(segment[2], 16) - int(segment[1], 16)
    entries = collections.defaultdict(list)
    for line in text("nm", "-n", "-S", "-C", binary).splitlines():
        parts = line.split(maxsplit=3)
        if len(parts) == 4 and parts[2] in ("t", "T", "w", "W"):
            start, size = int(parts[0], 16), int(parts[1], 16)
            if size:
                entries[start].append((size, parts[3]))
    addresses = sorted(entries)

    def lookup(pc):
        index = bisect.bisect_right(addresses, pc) - 1
        if index >= 0:
            start = addresses[index]
            names = {name for size, name in entries[start] if pc < start + size}
            if names:
                return " | ".join(sorted(names))
        return "<unknown>"

    return delta, lookup


def executable_mapping(pid, binary):
    mappings = []
    for line in Path(f"/proc/{pid}/maps").read_text().splitlines():
        parts = line.split(maxsplit=5)
        if len(parts) == 6 and parts[5] == str(binary.resolve()) and "x" in parts[1]:
            start, end = (int(pc, 16) for pc in parts[0].split("-"))
            mappings.append((start, end, int(parts[2], 16)))
    [mapping] = mappings
    return mapping


def measure(args, delta, root, role, request, response, count):
    trace = root / "records"
    trace.touch()
    os.truncate(trace, 16 + TRACE_SLOTS * ROW.size)
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    pin = ["taskset", "-c", str(args.cpu)]
    common = [
        "--codec=prost", "--compression=identity", f"--req-bytes={request}",
        f"--resp-bytes={response}", "--payload-pattern=noise", "--payload-seed=7",
    ]
    server = subprocess.Popen(
        [*pin, args.server, "load-server", "--port=0", "--transport=" + role, *common],
        env=dict(env, LD_PRELOAD=str(args.hook.resolve()), RPC_ALLOCS=str(trace)),
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        ready = server.stdout.readline().strip()
        assert ready.startswith("READY "), ready
        address = dict(token.split("=", 1) for token in ready.split()[1:])["addr"]
        base, end, offset = executable_mapping(server.pid, args.server)
        with trace.open("r+b") as handle, mmap.mmap(handle.fileno(), 0) as data:
            data[8:16] = struct.pack("=Q", 1)
            try:
                subprocess.run(
                    [*pin, args.client, "load", "--transport=native", "--shape=unary",
                     "--warmup-rpcs=8", "--rate=128", "--max-in-flight=96",
                     f"--rpc-count={count}", "--connections=1", "--distribution=constant",
                     "--duration-secs=5", "--server_addr=" + address,
                     "--output=" + str(root / "out"), *common],
                    env=env, check=True, timeout=10, stdout=subprocess.DEVNULL,
                )
            finally:
                data[8:16] = struct.pack("=Q", 0)
            metrics = json.loads((root / "out").read_bytes())
            assert metrics["warmup_successful_rpcs"] == 8
            assert metrics["successful_rpcs"] == metrics["offered_rpcs"] == count
            assert metrics["payload_validation"] == "full-body"
            assert metrics["status_errors"] == {} and metrics["queue_overflows"] == 0
            used = struct.unpack_from("=Q", data)[0]
            assert used < TRACE_SLOTS
            histogram = collections.Counter()
            for i in range(used):
                size, *ips = ROW.unpack_from(data, 16 + i * ROW.size)
                pcs = tuple(ip - 1 - base + offset + delta for ip in ips if base <= ip < end)
                histogram[size, pcs] += 1
        return dict(
            transport=role, req=request, resp=response, n=count, warm=8,
            complete=metrics["successful_rpcs"], qover=metrics["queue_overflows"],
            allocs=used, bytes=sum(size * n for (size, _), n in histogram.items()),
            hist=[[size, stack, n] for (size, stack), n in histogram.most_common()],
        )
    finally:
        server.terminate()
        server.wait(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ["server", "client", "hook", "out"]:
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--reverse", action="store_true")
    args = parser.parse_args()
    delta, lookup = symbols(args.server)
    pairs = [("native", 32), ("tonic", 32), ("tonic", 96), ("native", 96)]
    shapes = [(1024, 1024), (0, 0), (1024, 0), (0, 1024)]
    if args.reverse:
        pairs.reverse()
        shapes.reverse()
    result = dict(cells=[], syms={})
    for key in ["server", "client"]:
        result[key] = hashlib.sha256(getattr(args, key).read_bytes()).hexdigest()
    for request, response in shapes:
        for role, count in pairs:
            with tempfile.TemporaryDirectory() as temp:
                row = measure(args, delta, Path(temp), role, request, response, count)
            result["cells"].append(row)
            for _, stack, _ in row["hist"]:
                for pc in stack:
                    result["syms"][pc] = lookup(pc)
            print(request, response, role, count, row["allocs"], row["bytes"], flush=True)
    args.out.write_bytes(gzip.compress(json.dumps(result, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
