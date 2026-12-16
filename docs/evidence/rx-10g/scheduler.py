"""Replay task polls on both sides of the four-reply plaintext benchmark."""
from argparse import ArgumentParser, Namespace
from collections import Counter
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
from runpy import run_path
from statistics import median
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
SMOKE = run_path("scripts/grpc-load-smoke.py")
REFERENCE = Path("docs/evidence/grpc-endpoints-20261216/plaintext/timing.json")
PEERS = ("native", "tonic")
COUNTS = (32, 256)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def schedule():
    # Cross both server orders with both count orders.
    for block in range(4):
        for n in COUNTS[::1 if block < 2 else -1]:
            for peer in PEERS[::1 if block % 2 else -1]:
                yield block, n, peer


def graph(path, expected):
    raw = path.read_bytes()
    lines = raw.decode().splitlines()
    require("events: Ir" in lines and "positions: line" in lines and
            f"summary: {expected}" in lines and f"totals: {expected}" in lines,
            "inconsistent instruction counters")
    edges, total = [], 0
    caller = target = pending = None
    for line in lines:
        if line.startswith("fn="):
            caller = line[3:]
        elif line.startswith("cfn="):
            target = line[4:]
        elif line.startswith("calls="):
            require(pending is None and caller and target, "invalid call graph")
            pending = int(line.split()[0][6:])
        elif line[:1].isdigit():
            _, ir = map(int, line.split())
            if pending is None:
                total += ir
            else:
                if "task3raw4poll" in target or "task5waker11wake_by" in target:
                    edges.append([caller, target, pending, ir])
                pending = None
    require(total == expected and pending is None and edges, "profile did not reconcile")
    return dict(total=total, edges=edges, digest=sha256(raw).hexdigest())


def cell(block, n, peer):
    return dict(pair=["native", "prost", peer, "prost"], compression="identity",
                shape="server_stream", tls=False, payload_bytes=1024,
                stream_messages=4, connections=1, in_flight=8, repeat=block)


def capture(build, source, output):
    binary = build.resolve() / "rpc-bench"

    def verified():
        manifest = SMOKE["verified_build"](binary.with_name("build.json"), binary, source.resolve(),
                                           require_allocation_counts=False)
        require(not manifest["allocation_counts"], "profiling a counting binary")
        require(manifest["source"] == json.loads(REFERENCE.read_text())["source"], "wrong source")
        return manifest

    start = verified()
    samples = []
    for block, n, peer in schedule():
        with TemporaryDirectory() as td:
            wd = Path(td)
            wrapper = wd / "valgrind-full"
            wrapper.write_text('#!/bin/sh\nexec valgrind --compress-strings=no --compress-pos=no --demangle=no "$@"\n')
            wrapper.chmod(0o700)
            args = Namespace(binary=binary, callgrind=wrapper, source_checkout=source, rpc_count=n, duration=15)
            folder = wd / "run"
            run = SMOKE["run_cell"](args, cell(block, n, peer), folder)
            require(run["passed"], run.get("error", "incomplete run"))
            info = {k: run[k] for k in ("cell", "environment", "metrics", "instruction_totals")}
            info["graphs"] = {side: graph(folder / f"{side}.callgrind", total)
                              for side, total in run["instruction_totals"].items()}
            samples.append(info)
            print(block, n, peer, run["instruction_totals"], flush=True)
    require(start == verified(), "build changed")
    data = dict(source=start["source"], binary_sha256=start["binary_sha256"],
                cpus=sorted(os.sched_getaffinity(0)), samples=samples)
    with output.open("xb") as f:
        f.write(gzip.compress(json.dumps(data).encode(), mtime=0))


def summarize(g, expected):
    """Charge each async task only at its top-level poll, never at a nested wake."""
    require(g["total"] == expected and expected > 0, "instruction total")
    counts = Counter(total=expected)
    for caller, target, calls, ir in g["edges"]:
        require(calls > 0 and ir >= 0, "edge cost")
        if "task5waker11wake_by" in target:
            counts["wakes"] += calls
            continue
        require("task3raw4poll" in target, "unknown edge")
        if "BlockingTask" in target:
            continue  # The worker also contains the polls we are charging.
        require("multi_thread6worker" in caller, "unexpected task dispatcher")
        task = "other"
        for marker, category in (("streaming_output_call", "producer"), ("accept_loop_with_slots", "connection"),
                                 ("serve_connection", "connection"), ("H2Stream", "stream"),
                                 ("run_parker", "parker"), ("run_closed_loop", "driver"),
                                 ("finish_h2_with_executor", "connection")):
            if marker in target:
                task = category
                break
        counts["polls"] += calls
        counts[task + "_polls"] += calls
        counts[task] += ir
        counts["charged"] += ir
    require(0 < counts["charged"] <= expected, "double-counted task work")
    counts["outside"] = expected - counts.pop("charged")
    return counts


def read(path):
    payload = json.loads(gzip.decompress(path.read_bytes()))
    ref = json.loads(REFERENCE.read_text())
    require(payload["source"] == ref["source"], "source changed")
    if path.resolve() == (HERE / "scheduler.json.gz").resolve():
        require(payload["binary_sha256"] == ref["binary_sha256"], "timing binary changed")
    groups = {}
    for row, (block, n, peer) in zip(payload["samples"], schedule(), strict=True):
        require(row["cell"] == cell(block, n, peer) and
                row["environment"] == {"TOKIO_WORKER_THREADS": "2"}, "workload changed")
        metrics = row["metrics"]
        SMOKE["validate_metrics"](metrics)
        require(metrics["successful_rpcs"] == metrics["attempted_rpcs"] == n, "call count")
        for side in ("server", "client"):
            result = summarize(row["graphs"][side], row["instruction_totals"][side])
            if side == "server":
                require(result["producer_polls"] >= n, "missing response producer")
            groups[block, peer, side, n] = result
    return groups


def report(groups):
    for side in ("server", "client"):
        for peer in PEERS:
            lo, hi = COUNTS
            slopes = []
            for b in range(4):
                a, z = (groups[b, peer, side, n] for n in COUNTS)
                slopes.append({k: (z[k] - a[k]) / (hi - lo) for k in z.keys() | a.keys()})
            print(side, peer)
            for field in sorted(set().union(*slopes)):
                values = [x.get(field, 0) for x in slopes]
                print(f"  {field}: {median(values):.2f} [{min(values):.2f}, {max(values):.2f}]")


if __name__ == "__main__":
    ap = ArgumentParser(description=__doc__)
    ap.add_argument("--source", type=Path)
    ap.add_argument("--build", type=Path)
    ap.add_argument("--data", type=Path)
    args = ap.parse_args()
    if args.source or args.build:
        if not (args.source and args.build and args.data) or args.data.exists():
            ap.error("use --build, --source and a new --data path together")
        capture(args.build, args.source, args.data)
    report(read(args.data or HERE / "scheduler.json.gz"))
