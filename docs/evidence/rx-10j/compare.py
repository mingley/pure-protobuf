"""Local RX-10j closed-loop screen. Run from the repo root with python3 -B."""
import argparse
import gzip
import hashlib
import json
from math import isclose
import os
from pathlib import Path
from runpy import run_path
import select
import signal
import time
from statistics import median
import subprocess
import tempfile

F = run_path("docs/evidence/rx-10f/delivery.py")
require, bench = F["require"], F["BENCH"]
orders, cpu = F["MATRIX"]["ORDERS"], F["MATRIX"]["cpu_stat"]
COUNT = 10_000
CASES = ("slots8", "slots1", "two-connections", "unary")
ARMS = ("aa-base", "aa-repeat", "ab-base", "ab-trial")
FIRST, TOTAL = "first_response_latency_nanos", "e2e_latency_nanos"


def jobs(primary):
    # Each arm appears once at each position and follows each other arm once.
    for block, order in enumerate(orders):
        for case in ([0] if primary else order):
            for arm in orders[(block + case) % len(orders)]:
                yield [block, CASES[case], ARMS[arm]]


def commands(case):
    depth = 1 if case == "slots1" else 8
    server, client = F["commands"]((0, depth, "native", False), COUNT)
    if case == "unary":
        client[client.index("--shape=server_stream")] = "--shape=unary"
        client.remove("--stream-msgs=4")
        client.remove("--first-response-latency")
    if case == "two-connections":
        client[client.index("--connections=1")] = "--connections=2"
    return [server, client]


def compact(m):
    # Check histogram totals before dropping buckets. Closed-loop service duplicates E2E.
    require(m.pop("service_latency_nanos") == m[TOTAL], "non-closed-loop measurements")
    for key in (TOTAL, FIRST):
        if key in m:
            d = m[key]
            h = d["histogram"]
            require(h["total_count"] == sum(b["count"] for b in h["buckets"]), "histogram")
            m[key] = dict(samples=h["total_count"], p50_nanos=d["p50_nanos"], p99_nanos=d["p99_nanos"])
    return m


def check(row, job):
    ready, m = row["ready"], row["metrics"]
    require(row["job"] == job and ready["transport"] == "native" and ready["compression"] == "identity"
            and ready["response_channel_depth"] == ("1" if job[1] == "slots1" else "8")
            and "reply_gap_ms" not in ready, "schedule or server")
    bench["validate_metrics"](m)
    require(m["attempted_rpcs"] == m["successful_rpcs"] == COUNT
            and m["payload_pattern"] == ready["payload_pattern"] == "zero"
            and m["payload_validation"] == ready["payload_validation"] == "length-only"
            and m["payload_request_bytes"] == m["payload_response_bytes"] == 1024
            and m["duration_nanos"] > 0 and isclose(m["throughput_qps"], COUNT * 1e9 / m["duration_nanos"]),
            "workload or rate")
    stream = job[1] != "unary"
    require((FIRST in m) == stream and m.get("first_response_samples") == (COUNT if stream else None),
            "first response observations")
    for key in ([TOTAL, FIRST] if stream else [TOTAL]):
        d = m[key]
        require(d["samples"] == COUNT and 0 < d["p50_nanos"] <= d["p99_nanos"], "latency")
    if stream:
        require(m[FIRST]["p99_nanos"] <= m[TOTAL]["p99_nanos"], "response after completion")


def run(base, trial, job, observe=None):
    _, case, arm = job
    server, client = commands(case)
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as folder:
        server_env = env
        if observe:
            snapshot = Path(folder) / "steps.bin"
            server_env = dict(env, RX_STEPS=str(snapshot), RX_COUNT=str(COUNT))
        with subprocess.Popen([trial if arm == "ab-trial" else base, *server[1:]], cwd=folder,
                              stdout=subprocess.PIPE, text=True, env=server_env) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), "server readiness")
                ready = dict(word.split("=", 1) for word in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "local address")
                subprocess.run([base, *client[1:], "--server_addr=" + addr], cwd=folder, env=env,
                               stdout=subprocess.DEVNULL, check=True, timeout=30)
                require(proc.poll() is None, "server exited")
                if observe:
                    proc.send_signal(signal.SIGUSR1)
                    for _ in range(500):
                        if snapshot.exists() or proc.poll() is not None:
                            break
                        time.sleep(.01)
                    require(snapshot.is_file(), "no budget snapshot")
                    observe(snapshot.read_bytes())
            finally:
                bench["stop"](proc)
        metrics = compact(json.loads((Path(folder) / "metrics.json").read_text()))
    return dict(job=job, ready=ready, metrics=metrics)


def setup(primary):
    return {case: commands(case) for case in (CASES[:1] if primary else CASES)}


def capture(out, binaries, primary):
    require(not out.exists() and not os.environ.get("LD_PRELOAD"), "existing output or observer")
    base, trial = [p.resolve() for p in binaries]

    def hashes():
        return {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in (("base", base), ("trial", trial))}

    data = dict(sha256=hashes(), client="base", workers=2, primary=primary, commands=setup(primary),
                cpus=sorted(os.sched_getaffinity(0)), rows=[], start=cpu())
    require(data["sha256"]["base"] != data["sha256"]["trial"], "identical candidate")
    for job in jobs(primary):
        row = run(base, trial, job)
        check(row, job)
        data["rows"].append(row)
        if len(data["rows"]) % 4 == 0:
            print("done", *job[:2], flush=True)
    data["end"] = cpu()
    require(hashes() == data["sha256"], "binary changed")
    with out.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def report(out):
    data = json.loads(gzip.decompress(out.read_bytes()))
    primary = data["primary"]
    require(data["commands"] == setup(primary) and data["workers"] == 2 and data["client"] == "base"
            and data["sha256"]["base"] != data["sha256"]["trial"], "configuration")
    rows = {}
    for row, job in zip(data["rows"], jobs(primary), strict=True):
        check(row, job)
        rows[tuple(job)] = row["metrics"]
    print(data["sha256"], data["cpus"], COUNT * len(rows), "RPCs,",
          data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    print("case metric base trial (medians), A/A and A/B paired ratios (>1 favors second arm)")
    for case in data["commands"]:
        for key, label in ((FIRST, "first-p99-us"), (TOTAL, "end-p99-us"), ("throughput_qps", "QPS")):
            if case == "unary" and key == FIRST:
                continue
            def series(arm):
                values = [rows[i, case, arm][key] for i in range(len(orders))]
                return values if label == "QPS" else [v["p99_nanos"] / 1e3 for v in values]

            def ratios(left, right):
                rs = [y / x if label == "QPS" else x / y for x, y in zip(left, right, strict=True)]
                return f"{median(rs):.3f} [{', '.join(f'{v:.3f}' for v in rs)}]"

            aa, repeat, base, trial = map(series, ARMS)
            print(case, label, f"{median(base):.2f} {median(trial):.2f}", ratios(aa, repeat), ratios(base, trial))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--capture", nargs=2, type=Path, metavar=("BASE", "TRIAL"))
    p.add_argument("--primary-only", action="store_true", help="only capture the eight-slot, single-connection case")
    args = p.parse_args()
    if args.capture:
        capture(args.out, args.capture, args.primary_only)
    report(args.out)
