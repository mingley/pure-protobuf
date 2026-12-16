"""Compare interactive and batched Bidi clients against the same baseline peer."""
import argparse
import hashlib
import itertools
import json
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile

DEPTH = {"interactive": 1, "bulk": 16, "closed": 16}
METRICS = {"time": ("cpu_ns", "elapsed_ns", "batch_p50_ns", "batch_p99_ns"),
           "cg": ("instructions",), "count": ("allocations", "requested_bytes")}


def check(ok, message):
    if not ok:
        raise ValueError(message)


def validate(row):
    n, warm, depth = (row[k] for k in ("exchanges", "warmup", "depth"))
    check(n > 0 and warm > 0 and n % depth == warm % depth == 0, "invalid lengths")
    check(depth == DEPTH[row["op"]] and row["batches"] * depth == n, "invalid batches")
    expected = (n + warm) // depth if row["op"] == "closed" else 1
    check(row["server_calls"] == expected, "unexpected RPC count including warmup")
    check(row["prime"] == int(row["op"] != "closed"), "wrong priming exchange count")
    check(row["role"] in ("base", "wait"), "unexpected client")
    check(row["client_cpu"] != row["server_cpu"], "overlapping CPUs")
    check(row["name_bytes"] in (52, 1021), "unsupported payload")
    check(row["payload_bytes"] == (54 if row["name_bytes"] == 52 else 1024), "bad wire size")
    for mode, keys in METRICS.items():
        for key in keys:
            check((key in row) == (mode == row["mode"]), "wrong instrumentation")
    for key in METRICS[row["mode"]]:
        check(type(row[key]) is int and row[key] > 0, f"missing measurement: {key}")
    if row["mode"] == "time":
        check(row["batch_p50_ns"] <= row["batch_p99_ns"] <= row["elapsed_ns"], "bad timings")


def instructions(profile):
    # Require one complete Ir-only client window. A positive leading summary
    # alone can also come from a truncated or multi-event profile.
    events = re.findall(r"^events: (.+)$", profile, re.M)
    totals = re.findall(r"^totals: (.+)$", profile, re.M)
    summary = re.findall(r"^summary: (.+)$", profile, re.M)
    check(events == ["Ir"] and len(totals) == 1 and summary == totals
          and re.fullmatch(r"[1-9][0-9]*", totals[0]), "invalid Callgrind Ir totals")
    check(re.search(r"^(?:c?fn)=.*prep_srv::live_window$", profile, re.M),
          "missing live_window function")
    return int(totals[0])


def digest(path):
    with path.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()


def run(args, role, op, width, repeat, position, hashes, tmp):
    peer = ["taskset", "-c", str(args.server), args.peer, "serve", "1048576", "0"]
    cmd = ["taskset", "-c", str(args.client)]
    cg = tmp / f"{repeat}-{op}-{width}-{role}.cg"
    if args.mode == "cg":
        cmd.extend(["valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                    "--toggle-collect=*prep_srv::live_window", f"--callgrind-out-file={cg}"])
    with subprocess.Popen(peer, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as server:
        try:
            check(select.select([server.stdout], [], [], 10)[0], "peer not ready")
            addr = server.stdout.readline().strip()
            check(re.fullmatch(r"127\.0\.0\.1:\d+", addr), f"peer failed: {addr}")
            cmd.extend([getattr(args, role), "live-client", addr, op, str(args.n), str(width), str(args.warm)])
            result = subprocess.check_output(cmd, text=True, timeout=90)
            report, _ = server.communicate(input="\n", timeout=15)
            check(server.returncode == 0, "server failed")
        finally:
            if server.poll() is None:
                server.kill()
    calls, _, _, _, _ = map(int, report.split())
    n, depth, batches, p50, p99, elapsed, cpu, alloc, size = map(int, result.split())
    check(n == args.n, "short exchange count")
    check((alloc > 0 and size > 0) if args.mode == "count" else alloc == size == 0,
          "unexpected allocator mode")
    row = dict(mode=args.mode, role=role, op=op, rep=repeat, position=position,
               exchanges=n, depth=depth, batches=batches, server_calls=calls,
               prime=int(op != "closed"), warmup=args.warm, name_bytes=width,
               payload_bytes=54 if width == 52 else 1024, client_cpu=args.client,
               server_cpu=args.server, sha256=hashes)
    if args.mode == "cg":
        row.update(instructions=instructions(cg.read_text()))
    elif args.mode == "count":
        row.update(allocations=alloc, requested_bytes=size)
    else:
        row.update(cpu_ns=cpu, elapsed_ns=elapsed, batch_p50_ns=p50, batch_p99_ns=p99)
    validate(row)
    print(json.dumps(row, sort_keys=True), flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode", choices=METRICS)
    for key in ("base", "wait"):
        p.add_argument(key, type=Path)
    p.add_argument("--peer", type=Path, help="baseline time binary (default: base)")
    p.add_argument("--n", type=int, default=512)
    p.add_argument("--warm", type=int, default=64)
    p.add_argument("--width", type=int, nargs="+", choices=[52, 1021], default=[52])
    p.add_argument("--op", nargs="+", choices=DEPTH, default=list(DEPTH))
    p.add_argument("--rep", type=int, default=2)
    p.add_argument("--client", type=int, default=3)
    p.add_argument("--server", type=int, default=2)
    args = p.parse_args()
    if not args.peer:
        args.peer = args.base
    check(args.n > 0 and args.warm > 0 and args.rep > 0, "nonpositive size")
    check(all(args.n % DEPTH[k] == args.warm % DEPTH[k] == 0 for k in args.op), "incomplete batch")
    check(len({args.server, args.client}) == 2 and
          {args.client, args.server} <= os.sched_getaffinity(0), "need two distinct available CPUs")
    check("LD_PRELOAD" not in os.environ, "clear allocator overrides")
    files = {k: getattr(args, k).resolve(strict=True) for k in ("peer", "base", "wait")}
    hashes = {k: digest(v) for k, v in files.items()}
    check(hashes["base"] != hashes["wait"], "identical clients")
    with tempfile.TemporaryDirectory() as tmp:
        for rep, width, op in itertools.product(range(args.rep), args.width, args.op):
            for pos, role in enumerate(("wait", "base") if rep % 2 else ("base", "wait")):
                run(args, role, op, width, rep, pos, hashes, Path(tmp))
    check(hashes == {k: digest(v) for k, v in files.items()}, "binary changed")
