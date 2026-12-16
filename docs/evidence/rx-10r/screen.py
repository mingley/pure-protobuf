"""RX-10r. Compare first-reply batching with a fixed native Prost client."""
import argparse
from collections import defaultdict
import gzip
import hashlib
from itertools import product
import json
import math
import os
from pathlib import Path
import re
import select
from statistics import median
import subprocess
import sys
import tempfile

sys.path.insert(0, "docs/evidence/rx-10o")
import run
import pair
from pair import require, wire

SERVER = "eaf949585894c93a9e59e15edda4955ecea49b23"
CLIENT = "525860a3da24bd3d6e6dfd247827aec976c593e3"
ORDER = run.compare.orders
ARMS = ("base", "repeat", "trial", "tonic")
CASES = tuple(product((1, 8), (0, 10)))
DIST = (run.FIRST, run.TOTAL)
FILES = ("base", "trial", "client", "writes.so")


def schedule():
    # Four positions and each predecessor once, including an unchanged repeat.
    for block, order in enumerate(ORDER):
        for cell in order:
            depth, gap = CASES[cell]
            for index in ORDER[(block + cell) % 4]:
                yield [block, depth, gap, ARMS[index]]


def commands(job, mode):
    block, depth, gap, arm = job
    n = {"closed": (2048, 64), "writes": (128, 32), "fixed": (512, 32)}[mode][bool(gap)]
    peer = "tonic" if arm == "tonic" else "native"
    server, client = run.commands([block, depth, peer, "stock"], n)
    server.extend(["--req-bytes=1024", "--resp-bytes=1024"])
    for cmd in (server, client):
        cmd.extend(["--payload-pattern=noise", "--payload-seed=7"])
    if gap:
        server.append(f"--reply-gap-ms={gap}")
    if mode == "fixed":
        client.extend(["--distribution=constant", f"--rate={100 if gap else 2000}"])
    return n, peer, [server, client]


def writes(raw, n):
    # Validate every syscall boundary, every response HEADERS/trailers pair,
    # and exactly four framed 1 KiB replies on each odd stream.
    pair.boundaries(raw, n)
    first = {}
    frames = 0
    for sid, size, kind, flags in raw["frames"]:
        if kind == 0 and size:
            first.setdefault(sid, size)
            frames += 1
    require(len(first) == n, "missing DATA")
    return dict(writes=sum(c[4] > 0 for c in raw["calls"]), data_frames=frames,
                multiple=sum(size >= 2 * pair.MESSAGE for size in first.values()))


def read(trace):
    trace.seek(0)
    header = trace.read(wire.HEADER.size)
    size, *_ = wire.HEADER.unpack(header)
    require(size >= len(header), "missing trace")
    raw = wire.unpack(header + trace.read(size - len(header)), bytes(32), b"")
    return {k: raw[k] for k in ("calls", "frames", "bytes")}


def compact(m, mode):
    if mode != "fixed":
        require(m["service_latency_nanos"] == m[run.TOTAL], "closed-loop service")
    for key in (*DIST, "service_latency_nanos"):
        dist = m[key]
        hist = dist["histogram"]
        count = hist["total_count"]
        require(dist["unit"] == "nanoseconds" and count == sum(b["count"] for b in hist["buckets"]),
                "histogram total")
        m[key] = dict(samples=count, p50=dist["p50_nanos"], p99=dist["p99_nanos"])
    return m


def launch(out, job, mode):
    n, _, cmds = commands(job, mode)
    server, client = cmds
    binary = out / ("trial" if job[-1] == "trial" else "base")
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryFile() as trace:
        se, fds = env, ()
        if mode == "writes":
            trace.truncate(32 + (16*n+1024)*wire.CALL.size + (12*n+512)*wire.FRAME.size)
            fds = (trace.fileno(),)
            se = dict(env, LD_PRELOAD=str(out/"writes.so"), RX10K_TRACE_FD=str(fds[0]))
        with subprocess.Popen([binary, *server[1:]], env=se, cwd=tmp, pass_fds=fds,
                              stdout=subprocess.PIPE, text=True) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), "server readiness")
                ready = dict(p.split("=", 1) for p in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "loopback fixture only")
                result = subprocess.run([out/"client", *client[1:], "--server_addr=" + addr],
                                        env=env, cwd=tmp, timeout=30, stdout=subprocess.DEVNULL)
                require(proc.poll() is None, "server exited early")
            finally:
                run.F["BENCH"]["stop"](proc)
        metrics = compact(json.loads((Path(tmp)/"metrics.json").read_text()), mode)
        row = dict(job=job, commands=cmds, ready=ready, metrics=metrics, client_exit=result.returncode)
        if mode == "writes":
            row["wire"] = read(trace)
        return row


def check(row, job, mode):
    n, peer, cmds = commands(job, mode)
    _, depth, gap, arm = job
    require(row["job"] == job and row["commands"] == cmds, "workload or order")
    ready, m = row["ready"], row["metrics"]
    require(ready["response_channel_depth"] == str(depth) and ready["transport"] == peer
            and ready["compression"] == "identity"
            and ready.get("reply_gap_ms") == (str(gap) if gap else None), "server")
    payload = dict(payload_pattern="noise", payload_seed=7, payload_validation="full-body",
                   payload_request_bytes=1024, payload_response_bytes=1024)
    require(payload.items() <= m.items() and
            all(ready[k] == str(v) for k, v in payload.items()), "payload checks")
    require(type(row["client_exit"]) is int and row["client_exit"] == 0, "unsuccessful client")
    run.F["BENCH"]["validate_metrics"](m)
    require(m["successful_rpcs"] == m["attempted_rpcs"] == m["first_response_samples"] == n
            and m["duration_nanos"] > 0 and math.isclose(m["throughput_qps"], n*1e9/m["duration_nanos"]),
            "population or rate")
    for key in (*DIST, "service_latency_nanos"):
        dist = m[key]
        require(dist["samples"] == n and 0 < dist["p50"] <= dist["p99"] <= m["duration_nanos"], key)
    require(all(m[run.FIRST][q] <= m[run.TOTAL][q] for q in ("p50", "p99")), "response after completion")
    require(("wire" in row) == (mode == "writes"), "observer")
    if mode == "writes":
        return {k: v/n for k, v in writes(row["wire"], n).items()}
    return dict(qps=m["throughput_qps"], first=m[run.FIRST]["p99"]/1e3, done=m[run.TOTAL]["p99"]/1e3)


def capture(out, dest, mode):
    require(not os.environ.get("LD_PRELOAD") and not any(k.startswith("RX10") for k in os.environ),
            "observer already enabled")
    def hashes():
        return {name: hashlib.sha256((out/name).read_bytes()).hexdigest() for name in FILES}
    cfg = dict(server=SERVER, client=CLIENT, hashes=hashes(), mode=mode, workers=2,
               cpus=sorted(os.sched_getaffinity(0)), start=run.compare.cpu())
    with gzip.open(dest, "xt", compresslevel=3) as s:
        def emit(row):
            s.write(json.dumps(row, separators=(",", ":"), allow_nan=False)+"\n")
        emit(cfg)
        for job in schedule():
            row = launch(out, job, mode)
            emit(row)
            check(row, job, mode)
            if job[-1] == "trial":
                print("done", mode, *job, flush=True)
        require(cfg["hashes"] == hashes(), "changed binary")
        emit(dict(end=run.compare.cpu()))


def load(path):
    cells = defaultdict(lambda: defaultdict(list))
    count = 0
    with gzip.open(path, "rt") as s:
        cfg = json.loads(next(s))
        h, mode = cfg["hashes"], cfg["mode"]
        require(cfg["server"] == SERVER and cfg["client"] == CLIENT and cfg["workers"] == 2
                and len(set(cfg["cpus"])) == len(cfg["cpus"]) > 0
                and set(h) == set(FILES) and len(set(h.values())) == 4
                and all(re.fullmatch(r"[a-f0-9]{64}", v) for v in h.values()), "build")
        for job in schedule():
            row = json.loads(next(s))
            _, depth, gap, arm = job
            cells[depth, gap][arm].append(check(row, job, mode))
            count += row["metrics"]["successful_rpcs"]
        end = json.loads(next(s))["end"]
        require(not s.read(), "extra rows")
    return cfg, cells, count, end["nr_throttled"] - cfg["start"]["nr_throttled"]


def report(path):
    cfg, cells, count, throttles = load(path)
    print(cfg["mode"], count, "successes, throttles", throttles)
    for shape in CASES:
        print("slots and gap ms", *shape)
        arms = cells[shape]
        for name in ARMS:
            print(" ", name, *(f"{key}={median(r[key] for r in arms[name]):.3f}" for key in arms[name][0]))
        for a, b in (("repeat", "base"), ("trial", "base"), ("trial", "repeat"), ("trial", "tonic")):
            for key in arms[a][0]:
                if key == "multiple":
                    continue
                ratios = [x[key]/y[key] if key == "qps" else y[key]/x[key]
                          for x, y in zip(arms[a], arms[b], strict=True)]
                label = "fewer" if key in {"writes", "data_frames"} else "faster"
                print(f"  {a} vs {b} {key} {median(ratios):.3f}x, "
                      f"{sum(r>1 for r in ratios)}/4 {label}, {sum(r>=1.5 for r in ratios)}/4 at 1.5x")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("build", nargs="?", type=Path)
    p.add_argument("--output", type=Path)
    p.add_argument("--report", type=Path)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--fixed", action="store_true")
    mode.add_argument("--writes", action="store_true")
    a = p.parse_args()
    if a.report and not a.output and not a.build:
        report(a.report)
    elif a.build and a.output and not a.report:
        capture(a.build.resolve(), a.output, "fixed" if a.fixed else "writes" if a.writes else "closed")
        report(a.output)
    else:
        p.error("provide BUILD --output RESULTS.gz or --report RESULTS.gz")
