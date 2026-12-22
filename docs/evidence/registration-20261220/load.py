"""Compare native gRPC clients or servers with a fixed Tonic peer on Linux."""
import argparse
import fcntl
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import re
import resource
import subprocess
import tempfile

ARMS = ("before", "after", "repeat", "tonic")
# Test name, shape, number of messages, request and reply sizes, active cap, rate, gap.
CASES = [
    ("empty", "unary", 1, 0, 0, 1, 0, 0),
    ("unary", "unary", 1, 1024, 1024, 8, 0, 0),
    ("generated", "unary", 1, 1024, 1024, 8, 0, 0),
    ("tls", "unary", 1, 1024, 1024, 8, 0, 0),
    ("stream", "server_stream", 4, 64, 64, 32, 0, 0),
    ("upload", "client_stream", 8, 1024, 0, 8, 0, 0),
    ("ping", "bidi", 8, 1024, 1024, 8, 0, 0),
    ("constant", "unary", 1, 1024, 1024, 64, 10000, 0),
    ("delayed", "server_stream", 2, 0, 64, 512, 6500, 10),
    ("overload", "server_stream", 2, 0, 64, 512, 25000, 10),
]
DURATION = 1.25
WARMUP = 8


def order(block, case):
    offset = block // 2 + 2 * (block % 2) + CASES.index(case)
    return [ARMS[(pos + offset) % 4] for pos in (0, 1, 3, 2)]


def server_cpu(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def child_cpu():
    u = resource.getrusage(resource.RUSAGE_CHILDREN)
    return u.ru_utime + u.ru_stime


def run(before, after, arm, case, masks, duration=DURATION, *,
        servers=False, frame_budget=None, fixed_client="tonic", warmup=WARMUP):
    name, shape, messages, req, resp, cap, rate, gap = case
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    sizes = ["--payload-pattern", "noise", "--req-bytes", str(req), "--resp-bytes", str(resp)]
    binary = after if arm == "after" else before
    wire = "pbrs" if name == "generated" and arm != "tonic" else "prost"
    transport = "tonic" if arm == "tonic" else "native"
    assert fixed_client == "tonic" or (servers and fixed_client == "native")
    fixed = (before, fixed_client, "prost")
    subject = (binary, transport, wire)
    srv, cli = (subject, fixed) if servers else (fixed, subject)
    server_cmd = ["taskset", "-c", masks[0], srv[0], "load-server", "--transport", srv[1],
                  "--codec", srv[2], "--port", "0", *sizes]
    client_cmd = ["taskset", "-c", masks[1], cli[0], "load", "--transport", cli[1],
                  "--codec", cli[2], "--connections", "1", "--warmup-rpcs", str(warmup),
                  "--shape", shape, "--stream-msgs", str(messages), "--max-in-flight", str(cap),
                  "--duration-secs", str(duration), "--distribution", "constant" if rate else "closed",
                  *sizes]
    if frame_budget is not None:
        assert servers and srv[1] == "native"
        server_cmd += ["--data-frame-budget", str(frame_budget)]
    if name == "tls":
        data = Path("pbrs-grpc/tests/tls_data")
        server_cmd += ["--tls-cert", data / "server.crt", "--tls-key", data / "server.key"]
        client_cmd += ["--tls-ca", data / "ca.crt", "--tls-server-name", "localhost"]
    if rate:
        client_cmd += ["--rate", str(rate)]
    if gap:
        server_cmd += ["--reply-gap-ms", str(gap)]
    if shape == "server_stream":
        client_cmd.append("--first-response-latency")
    with tempfile.TemporaryDirectory() as folder, subprocess.Popen(
        server_cmd, env=env, text=True, stdout=subprocess.PIPE
    ) as server:
        try:
            ready = server.stdout.readline().strip()
            assert f"transport={srv[1]} codec={srv[2]}" in ready and "payload_pattern=noise" in ready, ready
            if frame_budget is not None:
                assert f"data_frame_budget={frame_budget}" in ready.split(), ready
            if gap:
                assert f"reply_gap_ms={gap}" in ready
            path = Path(folder) / "result.json"
            addr = re.search(r"addr=(\S+)", ready)[1]
            cmd = [*client_cmd, "--server_addr", addr, "--output", path]
            s, c = server_cpu(server.pid), child_cpu()
            proc = subprocess.run(cmd, env=env, text=True, capture_output=True, timeout=40)
            client = child_cpu() - c
            elapsed = server_cpu(server.pid) - s
            status = Path(f"/proc/{server.pid}/status").read_text()
            peak = int(re.search(r"VmHWM:\s+(\d+) kB", status)[1])
            if not path.exists() or proc.returncode not in (0, 1) or server.poll() is not None:
                raise RuntimeError((name, arm, proc.returncode, proc.stderr[-700:], proc.stdout[-500:]))
            metrics = json.loads(path.read_text())
        finally:
            server.terminate()
            server.wait(timeout=10)
    for key in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
        if metrics.get(key):
            metrics[key].pop("histogram", None)
            metrics[key].pop("raw_samples_nanos", None)
    return dict(arm=arm, transport=transport, codec=wire, status=proc.returncode, client_cpu=client,
                server_cpu=elapsed, server_peak_kib=peak, metrics=metrics)


def identity(*paths):
    return [hashlib.sha256(p.read_bytes()).hexdigest() for p in paths]


def main(args):
    hashes = identity(args.before, args.after)
    assert hashes[0] != hashes[1]
    cpus = [set(map(int, m.split(","))) for m in args.cpus]
    assert all(len(c) == 2 for c in cpus) and not cpus[0] & cpus[1]
    assert set.union(*cpus) <= os.sched_getaffinity(0)
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    args.out.mkdir(parents=True)
    for block in range(8):
        masks = args.cpus[::1 if block % 2 == 0 else -1]
        cases = CASES.copy()
        random.Random(951 + block).shuffle(cases)
        for case in cases:
            filename = args.out / f"{block}-{case[0]}.json.gz"
            with open(lock, "a") as handle:
                fcntl.flock(handle, fcntl.LOCK_EX)
                rows = [run(args.before, args.after, arm, case, masks, servers=args.servers)
                        for arm in order(block, case)]
            entry = dict(block=block, case=case, masks=masks, hashes=hashes, rows=rows)
            if args.servers:
                entry["subject"] = "server"
            filename.write_bytes(gzip.compress(json.dumps(entry, separators=(",", ":")).encode(), mtime=0))
            print(block, case[0], [(r["arm"], r["metrics"]["successful_rpcs"], r["status"])
                                   for r in rows], flush=True)
    assert hashes == identity(args.before, args.after)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--cpus", nargs=2, default=["0,1", "2,3"])
    parser.add_argument("--servers", action="store_true", help="vary the server and fix the Tonic client")
    main(parser.parse_args())
