#!/usr/bin/env python3
"""CL-09m. Isolated, single-flight baseline/repeat/trial stop check on Linux."""
import argparse
import datetime
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import re
import selectors
import subprocess

BASE = "eaf949585894c93a9e59e15edda4955ecea49b23"
SOURCES = {
    "base": "5e68cfa833473efb2a07d4f7840dcede94409bded215f85598da7fdf5816f22e",
    "candidate": "6e39d68063eb4a145ef51e865075ee79ff8d9fcc909636111d3d8dd70b154bc2",
}
PROBE = "2b41e79b34df9c58e285d06a32cfbb5576ecf0a6b8ad3c77276808a7361c77f4"
OPS = ("unary", "download", "upload", "bidi")
ROLES = ("base", "candidate", "repeat")
CELLS = list(itertools.product(OPS, (0, 5000000), (0, 250)))
CLIENT = "ok wall_ns cpu_ns p50_ns p99_ns lag99_ns rpc99_ns max_ns late rss_kib".split()
SERVER = "calls future_bytes allocs bytes peer_cpu_ns".split()
CG = Path("/sys/fs/cgroup")
WARM, WIDTH = 64, 54


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def schedule(blocks):
    for b in range(blocks):
        shift = b * 5 % len(CELLS)
        for op, cap, period in CELLS[shift:] + CELLS[:shift]:
            # Rotate within each triple. Each role occupies each slot once per three blocks.
            j = (b + CELLS.index((op, cap, period))) % 3
            order = ROLES[j:] + ROLES[:j]
            for role in (order if b < 3 else order[::-1]):
                yield dict(block=b, op=op, cap_us=cap, offer_us=period, role=role)


def sha(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def pins(root):
    check((root / "source.txt").read_text().strip() == BASE, "baseline pin")
    records = {}
    for role, source in SOURCES.items():
        exe = role + "/time"
        lines = (root / (exe + ".sha256")).read_text().splitlines()
        records[role] = sha(root / exe)
        check(lines == [
            f"{records[role]}  {exe}",
            f"{source}  src/pbrs-grpc/src/client/call.rs",
            f"{PROBE}  src/pbrs-grpc/src/bin/prep-srv.rs",
        ], "build/hash mismatch " + role)
    check(len(set(records.values())) == 2, "identical binaries")
    return records


def clocks():
    return {k: int(v) for k, v in (s.split() for s in (CG / "cpu.stat").read_text().splitlines())
            if k in ("nr_throttled", "throttled_usec")}


def fields(names, text):
    return dict(zip(names, map(int, text.split()), strict=True))


def run(root, meta, case, massif=None):
    # Every process pair has the same peer executable and separate fresh runtimes.
    n, cap, period = meta["n"], str(case["cap_us"]), str(case["offer_us"])
    arm = "candidate" if case["role"] == "candidate" else "base"
    peer = ["taskset", "-c", str(meta["server"]), root / "base/time", "serve", "262144", cap]
    client = ["taskset", "-c", str(meta["client"]), root / arm / "time", "client"]
    warm = WARM
    if massif is not None:
        warm = 2
        client[3:3] = [
            "valgrind", "--tool=massif", "--quiet", "--stacks=yes", "--heap=no",
            "--peak-inaccuracy=0.0", "--max-snapshots=160", f"--massif-out-file={massif}"]
    before = clocks()
    p = subprocess.Popen(peer, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        with selectors.DefaultSelector() as sel:
            sel.register(p.stdout, selectors.EVENT_READ)
            check(sel.select(timeout=10), "peer readiness timeout")
        addr = p.stdout.readline().strip()
        check(re.fullmatch(r"127\.0\.0\.1:[0-9]+", addr), "peer address")
        output = subprocess.check_output(
            [*client, addr, case["op"], str(n), str(WIDTH), cap], text=True,
            env=dict(os.environ, WARM=str(warm), OFFER_US=period), timeout=30)
        stats, _ = p.communicate(input="\n", timeout=15)
        check(p.returncode == 0, f"peer exited {p.returncode}")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    after = clocks()
    throttle = {k: after[k] - before[k] for k in before}
    return dict(case, **fields(CLIENT, output), **fields(SERVER, stats), **throttle, errors=0)


def validate(r, n, warm=WARM):
    for k in [*CLIENT, *SERVER, "errors", "nr_throttled", "throttled_usec"]:
        check(type(r[k]) is int and r[k] >= 0, k)
    check(r["ok"] == n and r["calls"] == n + warm and r["errors"] == 0, "RPC count")
    check(r["allocs"] == r["bytes"] == 0, "wrong build mode")
    check(min(r[k] for k in ("future_bytes", "peer_cpu_ns", "cpu_ns", "rss_kib")) > 0, "resource")
    check(0 < r["p50_ns"] <= r["p99_ns"] <= r["max_ns"] <= r["wall_ns"], "latency")
    check(0 < r["rpc99_ns"] <= r["p99_ns"] and r["lag99_ns"] <= r["p99_ns"], "p99")
    check(r["late"] <= (n if r["offer_us"] else 0), "late")
    check(r["wall_ns"] >= (n - 1) * r["offer_us"] * 1000, "early completion")


def capture(args):
    root, out = args.root.resolve(), args.out
    check(args.server != args.client and min(args.server, args.client) >= 0, "separate cores")
    check(1024 <= args.n <= 8192, "window size")
    meta = dict(baseline=BASE, source=SOURCES, probe=PROBE, executable=pins(root),
                utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                system=platform.platform(), cpu_max=(CG / "cpu.max").read_text().strip(),
                server=args.server, client=args.client, blocks=args.blocks, n=args.n,
                warm=WARM, name_bytes=WIDTH)
    out.mkdir()
    (out / "manifest.json").write_text(json.dumps(meta, indent=2) + "\n")
    with (out / "rows.jsonl").open("x") as log:
        for case in schedule(args.blocks):
            try:
                row = run(root, meta, case)
                validate(row, args.n)
                print(json.dumps(row, separators=(",", ":")), file=log, flush=True)
            except BaseException as exc:
                (out / "failure.json").write_text(json.dumps(dict(case, failure=str(exc))) + "\n")
                raise
    check(pins(root) == meta["executable"], "binary changed")
    print("Captured", sum(1 for _ in schedule(args.blocks)), "windows in", out)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=("capture",))
    p.add_argument("root", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--server", type=int, required=True)
    p.add_argument("--client", type=int, required=True)
    p.add_argument("--blocks", type=int, choices=(3, 6), default=3)
    p.add_argument("--n", type=int, default=1024)
    capture(p.parse_args())
