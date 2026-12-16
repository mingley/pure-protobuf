"""RX-10o closed-loop attribution pilot. From repo root; no external endpoints."""
import argparse
from collections import defaultdict
import gzip
from hashlib import sha256
import json
from math import ceil, isclose
import os
from pathlib import Path
import select
import signal
from statistics import median
import subprocess
import tempfile
import time

from pair import join, read, require, wire
from prepare_pair import PIN

compare = wire.compare
F, FIRST, TOTAL = compare.F, compare.FIRST, compare.TOTAL


def schedule(blocks, trace_only):
    for block in range(blocks):
        for depth in ((8, 1) if block % 2 == 0 else (1, 8)):
            modes = ["stock", "repeat", "trace"]
            shift = (block + int(depth == 1)) % 3
            choices = ["trace"] if trace_only else modes[shift:] + modes[:shift]
            for i, mode in enumerate(choices):
                peers = ["native", "tonic"]
                if (i + block + int(depth == 1)) % 2:
                    peers.reverse()
                for peer in peers:
                    yield [block, depth, peer, mode]


def commands(job, n):
    block, depth, peer, mode = job
    return list(F["commands"]((block, depth, peer, mode == "trace"), n))


def check(row, job, n):
    _, depth, peer, mode = job
    require(row["job"] == job and row["commands"] == commands(job, n), "job")
    ready, m = row["ready"], row["metrics"]
    require(ready["transport"] == peer and ready["response_channel_depth"] == str(depth)
            and ready["compression"] == "identity" and "reply_gap_ms" not in ready, "server")
    F["BENCH"]["validate_metrics"](m)
    require(m["attempted_rpcs"] == m["successful_rpcs"] == m["first_response_samples"] == n
            and m["payload_pattern"] == ready["payload_pattern"] == "zero"
            and m["payload_validation"] == ready["payload_validation"] == "length-only"
            and m["payload_request_bytes"] == m["payload_response_bytes"] == 1024
            and m["duration_nanos"] > 0 and isclose(m["throughput_qps"], n * 1e9 / m["duration_nanos"]),
            "traffic or accounting")
    for key in (FIRST, TOTAL):
        require(m[key]["samples"] == n and 0 < m[key]["p50_nanos"] <= m[key]["p99_nanos"], "samples")
    require(m[FIRST]["p99_nanos"] <= m[TOTAL]["p99_nanos"], "first after completion")
    require(("raw" in row) == (mode == "trace"), "instrumentation")
    if mode != "trace":
        return []
    calls = join(row["raw"], peer, n)
    return sorted(calls, key=lambda c: (c["start"] - c["decoded"], c["sid"]))[:ceil(n / 100)]


def launch(out, job, n):
    on = job[3] == "trace"
    binary = out / ("obs" if on else "stock")
    server, client = commands(job, n)
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as folder, tempfile.TemporaryFile() as trace:
        root = Path(folder)
        steps, stages, reply = (root / name for name in ("steps", "stages", "client"))
        se, ce, fds = env, env, ()
        if on:
            trace.truncate(32 + (16 * n + 1024) * wire.CALL.size + (12 * n + 512) * wire.FRAME.size)
            fds = (trace.fileno(),)
            se = dict(env, LD_PRELOAD=str(out / "socket.so"), RX10K_TRACE_FD=str(fds[0]),
                      RX10_COUNT=str(n), RX10_STAGES=str(stages), RX_STEPS=str(steps))
            ce = dict(env, RX_CLIENT_COUNT=str(n), RX_CLIENT_TRACE=str(reply))
        with subprocess.Popen([binary, *server[1:]], cwd=root, pass_fds=fds, env=se,
                              text=True, stdout=subprocess.PIPE) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "server readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), f"readiness {line!r} {proc.poll()}")
                ready = dict(item.split("=", 1) for item in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "non-loopback endpoint")
                subprocess.run([binary, *client[1:], "--server_addr=" + addr], env=ce, cwd=root,
                               check=True, timeout=30, stdout=subprocess.DEVNULL)
                require(proc.poll() is None, "server exited")
                if on:
                    proc.send_signal(signal.SIGUSR1)
                    for _ in range(500):
                        if stages.is_file() or proc.poll() is not None:
                            break
                        time.sleep(.01)
                    require(stages.is_file() and steps.is_file() and reply.is_file(), "missing snapshot")
            finally:
                F["BENCH"]["stop"](proc)
        metrics = compare.compact(json.loads((root / "metrics.json").read_text()))
        row = dict(job=job, ready=ready, metrics=metrics, commands=[server, client])
        if on:
            row["raw"] = read(trace, steps.read_bytes(), stages.read_bytes(), reply.read_bytes(), n)
        return row


def hashes(out):
    return {f: sha256((out / f).read_bytes()).hexdigest() for f in ("obs", "stock", "socket.so")}


def capture(out, path, count, blocks, trace_only):
    require(not os.environ.get("LD_PRELOAD") and not any(
        key.startswith(("RX_CLIENT_", "RX10", "RX_STEPS")) for key in os.environ), "observer environment")
    h = hashes(out)
    require(len(set(h.values())) == 3, "duplicate binaries")
    cfg = dict(pin=PIN, hashes=h, cpus=sorted(os.sched_getaffinity(0)), workers=2,
               count=count, blocks=blocks, trace_only=trace_only, begin=compare.cpu())
    with gzip.open(path, "xt", compresslevel=3) as log:
        def emit(item):
            log.write(json.dumps(item, separators=(",", ":")) + "\n")
            log.flush()
        emit(cfg)
        for job in schedule(blocks, trace_only):
            row = launch(out, job, count)
            tail = check(row, job, count)
            m = row["metrics"]
            extra = ""
            if tail and job[2] == "native":
                extra = f"deferred in tail {sum(c['deferred'] for c in tail)}/{len(tail)}"
            print(*job, "p99 µs", *(round(m[k]["p99_nanos"] / 1000, 1) for k in (FIRST, TOTAL)),
                  extra, flush=True)
            emit(row)
            del row
        require(hashes(out) == h, "binaries changed")
        emit(dict(end=compare.cpu()))


def report(path):
    groups = defaultdict(list)
    tails = defaultdict(list)
    with gzip.open(path, "rt") as log:
        cfg = json.loads(next(log))
        require(cfg["pin"] == PIN and cfg["workers"] == 2 and len(set(cfg["hashes"].values())) == 3, "config")
        for job in schedule(cfg["blocks"], cfg["trace_only"]):
            row = json.loads(next(log))
            tail = check(row, job, cfg["count"])
            key = tuple(job[1:])
            groups[key].append(row["metrics"])
            tails[key].extend(tail)
            del row
        end = json.loads(next(log))["end"]
        require(not log.read(), "extra rows")
    print("nr_throttled delta", end["nr_throttled"] - cfg["begin"]["nr_throttled"])
    print("depth peer arm | median first p99 µs | completion p99 µs | successes/s | deferred in first-reply tail")
    for key, metrics in sorted(groups.items()):
        ts = tails[key]
        summary = "-" if not ts or key[1] != "native" else f"{sum(r['deferred'] for r in ts)}/{len(ts)}"
        print(*key, *(round(median(m[k]["p99_nanos"] for m in metrics) / 1000, 1) for k in (FIRST, TOTAL)),
              round(median(m["throughput_qps"] for m in metrics)), summary)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path, help="build.sh directory")
    p.add_argument("--count", default=2048, type=int, choices=range(1, 16385), metavar="N")
    p.add_argument("--blocks", default=6, type=int, choices=range(1, 13))
    p.add_argument("--trace-only", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--report", type=Path, help="validate a previous capture without launching processes")
    p.add_argument("--result", type=Path)
    args = p.parse_args()
    if args.report:
        report(args.report)
    elif args.dry_run:
        jobs = list(schedule(args.blocks, args.trace_only))
        print(PIN, len(jobs), "launches", len(jobs) * args.count, "calls")
        clients = set()
        for job in jobs:
            srv, cli = commands(job, args.count)
            require("--transport=" + job[2] in srv and "--response-channel-depth=" + str(job[1]) in srv, "peer")
            clients.add(tuple(cli))
        require(len(clients) == 1, "inconsistent client")
        print(" ".join(clients.pop()))
    else:
        mode = "trace" if args.trace_only else "paired"
        dest = args.result or args.out / f"{mode}-{args.count}-{args.blocks}.jsonl.gz"
        print("writing", dest, flush=True)
        capture(args.out.resolve(), dest, args.count, args.blocks, args.trace_only)
        report(dest)
