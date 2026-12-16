"""Measure first and final delivery at a fixed native client, with an observer control."""
import argparse
import gzip
import json
import math
import os
from pathlib import Path
import platform
from runpy import run_path
import select
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
BENCH = run_path("scripts/grpc-load-smoke.py")
MATRIX = run_path("docs/evidence/grpc-matched-endpoints-20261203/run.py")
COUNT = 16384
PEERS = ("native", "tonic")
PROFILES = ("shared", "split", "warm", "noise")
ARMS = [(s, observe) for observe in (False, True) for s in PEERS]
CPUS = [0, 1, 2, 3]
REFERENCE = Path("docs/evidence/grpc-endpoints-20261216/plaintext/timing.json")


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def schedule():
    # Balance position and the preceding arm within each four-run block.
    orders = MATRIX["ORDERS"]
    for block, order in enumerate(orders):
        for profile in order:
            for arm in orders[(block + profile) % len(orders)]:
                yield block, PROFILES[profile], *ARMS[arm]


def commands(block, profile, peer, observe):
    halves = ["0,1", "2,3"]
    server_cpus = halves[block % 2] if profile == "split" else "0-3"
    client_cpus = halves[1 - block % 2] if profile == "split" else "0-3"
    server = ["taskset", "-c", server_cpus, "rpc-bench", "load-server", "--port=0",
              f"--transport={peer}", "--codec=prost", "--compression=identity"]
    client = ["taskset", "-c", client_cpus, "rpc-bench", "load", "--transport=native", "--codec=prost",
              "--shape=server_stream", "--req-bytes=1024", "--resp-bytes=1024", "--stream-msgs=4",
              "--connections=1", "--max-in-flight=8", "--duration-secs=15", "--compression=identity",
              "--output=metrics.json", f"--rpc-count={COUNT}"]
    if profile == "warm":
        client.append("--warmup-rpcs=32")
    if profile == "noise":
        server.extend(["--req-bytes=1024", "--resp-bytes=1024"])
        for cmd in (client, server):
            cmd.extend(["--payload-pattern=noise", "--payload-seed=7"])
    if observe:
        client.append("--first-response-latency")
    return [server, client]


def run(binary, folder, job):
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server, client = commands(*job)
    for cmd in (server, client):
        cmd[3] = binary
    with (folder / "server.log").open("w") as log, subprocess.Popen(
        server, cwd=folder, env=env, stdout=subprocess.PIPE, stderr=log, text=True
    ) as proc:
        try:
            if not select.select([proc.stdout], [], [], 10)[0]:
                raise TimeoutError("server readiness")
            line = proc.stdout.readline()
            require(line.startswith("READY "), "server failed to start")
            ready = dict(word.split("=", 1) for word in line.split()[1:])
            addr = ready.pop("addr")
            require(addr == "127.0.0.1:" + ready.pop("port"), "wrong listener")
            before = BENCH["counters"](proc.pid)
            subprocess.run([*client, "--server_addr=" + addr], cwd=folder, env=env,
                           check=True, stdout=subprocess.DEVNULL, timeout=30)
            after = BENCH["counters"](proc.pid)
            require(proc.poll() is None, "server exited before teardown")
        finally:
            BENCH["stop"](proc)
    for cmd in (server, client):
        cmd[3] = binary.name
    return dict(job=job, commands=[server, client], server_ready=ready,
                server_cpu_s=BENCH["cpu_seconds"](before, after),
                metrics=json.loads((folder / "metrics.json").read_text()))


def check(row, job):
    _, profile, peer, observe = job
    require(tuple(row["job"]) == job and row["commands"] == commands(*job), "wrong schedule or command")
    ready, m = row["server_ready"], row["metrics"]
    require(ready["transport"] == peer and ready["compression"] == "identity" and
            ready["response_channel_depth"] == "8" and "reply_gap_ms" not in ready, "server mismatch")
    noise = profile == "noise"
    payload = dict(payload_pattern="noise" if noise else "zero", payload_seed=7 if noise else 20261026,
                   payload_validation="full-body" if noise else "length-only",
                   payload_request_bytes=1024, payload_response_bytes=1024)
    require(payload.items() <= m.items(), "client payload")
    if not noise:
        payload.update(payload_request_bytes=0, payload_response_bytes=0)
    require(all(ready[k] == str(v) for k, v in payload.items()), "server payload")
    BENCH["validate_metrics"](m)
    require(m["attempted_rpcs"] == m["successful_rpcs"] == COUNT and row["server_cpu_s"] > 0 and
            math.isclose(m["throughput_qps"], COUNT * 1e9 / m["duration_nanos"]), "population or rate")
    require(m.get("warmup_successful_rpcs", 0) == (32 if profile == "warm" else 0), "warmup")
    require(("first_response_latency_nanos" in m) == observe and
            m.get("first_response_samples") == (COUNT if observe else None), "observer state")
    end = m["e2e_latency_nanos"]
    first = m.get("first_response_latency_nanos")
    for d in (end, first) if observe else (end,):
        require(d["histogram"]["total_count"] == COUNT and
                sum(b["count"] for b in d["histogram"]["buckets"]) == COUNT, "sample count")
        require(d["unit"] == "nanoseconds" and 0 < d["min_nanos"] <= d["p50_nanos"] <=
                d["p99_nanos"] <= d["max_nanos"] <= m["duration_nanos"] and
                d["min_nanos"] <= d["mean_nanos"] <= d["max_nanos"], "invalid latency")
    if observe:
        require(all(first[q + "_nanos"] <= end[q + "_nanos"] for q in ("min", "mean", "p50", "p99", "max")),
                "first response after completion")


def capture(build, source, output):
    require(not os.environ.get("LD_PRELOAD") and set(CPUS) <= os.sched_getaffinity(0), "host settings")
    binary = build.resolve() / "rpc-bench"

    def verify():
        info = BENCH["verified_build"](binary.with_name("build.json"), binary, source.resolve(),
                                       require_allocation_counts=False)
        require(not info["allocation_counts"], "instrumented build")
        require(info["source"] == json.loads(REFERENCE.read_text())["source"], "source revision")
        return info

    info = verify()
    data = dict(source=info["source"], tools=info["tools"], binary_sha256=info["binary_sha256"],
                workers=2, kernel=platform.release(), clock_ticks=os.sysconf("SC_CLK_TCK"),
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(), cells=[],
                cpu_model=next(s.split(":", 1)[1].strip() for s in Path("/proc/cpuinfo").read_text().splitlines()
                               if s.startswith("model name")))
    data["start"] = MATRIX["cpu_stat"]()
    for job in schedule():
        with tempfile.TemporaryDirectory() as temp:
            row = run(binary, Path(temp), job)
        check(row, job)
        data["cells"].append(row)
        if len(data["cells"]) % 16 == 0:
            print("completed block", job[0] + 1, flush=True)
    data["end"] = MATRIX["cpu_stat"]()
    require(verify() == info, "build changed during measurement")
    with output.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def read(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    ref = json.loads(REFERENCE.read_text())
    require(data["source"] == ref["source"] and data["workers"] == 2, "source or workers")
    if path.resolve() == (HERE / "delivery.json.gz").resolve():
        require(data["binary_sha256"] == ref["binary_sha256"], "different retained timing binary")
    print(data["source"]["commit"], data["binary_sha256"], len(data["cells"]) * COUNT,
          "timed RPCs,", data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttle events")
    rows = {}
    for row, job in zip(data["cells"], schedule(), strict=True):
        check(row, job)
        rows[job] = row["metrics"]
    return rows


def summaries(rows):
    for profile in PROFILES:
        for observe in (False, True):
            for peer in PEERS:
                cells = [rows[i, profile, peer, observe] for i in range(4)]
                ends = [m["e2e_latency_nanos"] for m in cells]
                rate = median(m["throughput_qps"] for m in cells)
                latency = [median(d[p + "_nanos"] for d in ends) / 1000 for p in ("mean", "p99")]
                if observe:
                    firsts = [m["first_response_latency_nanos"] for m in cells]
                    latency += [median(d[p + "_nanos"] for d in firsts) / 1000 for p in ("mean", "p99")]
                    latency += [median(e["mean_nanos"] - f["mean_nanos"]
                                       for e, f in zip(ends, firsts, strict=True)) / 1000]
                yield profile, observe, peer, rate, latency


def table(rows):
    """Render the four paired rows of the published observer comparison."""
    values = {(p, on, peer): stats for p, on, peer, _, stats in summaries(rows)}
    labels = ("Shared CPUs", "Split CPUs", "Shared, 32 warmups", "Shared, noise and full validation")
    for profile, label in zip(PROFILES, labels, strict=True):
        pairs = []
        # Each column uses the same set of blocks on both servers.
        for observed, index, precision in ((False, 1, 0), (True, 3, 0), (True, 1, 0), (True, 4, 1)):
            pairs.append(" / ".join(f"{values[profile, observed, peer][index]:.{precision}f}"
                                    for peer in PEERS))
        yield "| " + " | ".join([label, *pairs]) + " |"


def report(rows):
    print(*table(rows), sep="\n")
    print("Profile observer server RPC/s completion mean/p99, first mean/p99, after first mean (µs)")
    for profile, observe, peer, rate, values in summaries(rows):
        print(profile, "on" if observe else "off", peer, round(rate), *(round(v, 1) for v in values))
    print("Native minus Tonic, per block (µs)")
    for profile in PROFILES:
        for observe in (False, True):
            for key in ("e2e", "first_response") if observe else ("e2e",):
                metric = key + "_latency_nanos"
                for p in ("mean_nanos", "p99_nanos"):
                    print(profile, "on" if observe else "off", key, p[:-6],
                          *(round((rows[b, profile, "native", observe][metric][p]
                                   - rows[b, profile, "tonic", observe][metric][p]) / 1000, 1)
                            for b in range(4)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, help="clean checkout of the measured revision")
    parser.add_argument("--build", type=Path, help="timing build from scripts/build-rpc-bench.py")
    parser.add_argument("--data", type=Path, help="existing capture or a fresh path with --build")
    args = parser.parse_args()
    if args.source or args.build:
        if not (args.source and args.build and args.data) or args.data.exists():
            parser.error("use --build, --source and a new --data path together")
        capture(args.build, args.source, args.data)
    report(read(args.data or HERE / "delivery.json.gz"))
