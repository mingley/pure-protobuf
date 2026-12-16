"""Compare request and first response frame timing on the SB-27r plaintext pair."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
from runpy import run_path
import select
import struct
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SB = Path("docs/evidence/grpc-endpoints-20261216")
DELIVERY = run_path(str(SB / "delivery.py"))
BENCH = DELIVERY["BENCH"]
MATRIX = DELIVERY["MATRIX"]
require = DELIVERY["require"]
ARMS = DELIVERY["ARMS"]
EVENT = struct.Struct("<QIIIBBBB")
FRAME_BYTES = 5 + 3 + 3 + 1024  # gRPC prefix, nested Payload, bytes field, body


def parse(trace, expected):
    # Each event ends at the successful syscall containing its last byte.
    trace.seek(0)
    count, accepts, reads, writes = struct.unpack("<4I", trace.read(16))
    require(accepts == 1 and 0 < count <= 32 * expected + 256, "trace size or accepts")
    by_stream = {}
    for ns, sid, length, batch, kind, flags, out, worker in EVENT.iter_unpack(trace.read(count * EVENT.size)):
        if not sid or kind not in (0, 1):
            continue
        req, resp = by_stream.setdefault(sid, ([], []))
        require(0 < batch <= (writes if out else reads) and worker > 0, "event")
        (resp if out else req).append((ns, batch, worker, kind, flags, length))
    require(set(by_stream) == set(range(1, expected * 2, 2)), "unexpected streams")
    calls = []
    for sid in sorted(by_stream):
        req, resp = by_stream[sid]
        require(req and req[0][3] == 1 and req[-1][3] == 0 and
                [r[4] & 1 for r in req] == [0] * (len(req) - 1) + [1], "request")
        require(len(resp) >= 3 and resp[0][3:5] == (1, 4) and resp[-1][3:5] == (1, 5), "headers")
        request, head = req[-1], resp[0]
        total = 0
        first = None
        for event in resp[1:-1]:
            require(event[3:5] == (0, 0), "expected unpadded DATA")
            total += event[5]
            if total >= FRAME_BYTES and first is None:
                first = event
        require(total == 4 * FRAME_BYTES and request[0] <= head[0] <= first[0] <= resp[-1][0],
                "response size or order")
        calls.append([head[0] - request[0], first[0] - head[0], first[1] - head[1],
                      int(head[2] != first[2]), int(request[2] != head[2]), len(resp) - 2])
    excerpt = [[sid, *by_stream[sid]] for sid in (1, 3)]
    return dict(reads=reads, writes=writes, calls=calls, excerpt=excerpt)


def jobs(pilot):
    for block in range(1 if pilot else 4):
        for depth in ((8, 1) if block % 2 == 0 else (1, 8)):
            for index in MATRIX["ORDERS"][(block + int(depth == 1)) % 4]:
                yield block, depth, *ARMS[index]


def commands(job, count):
    _, depth, peer, _ = job
    server, client = [cmd[3:] for cmd in DELIVERY["commands"](0, "shared", peer, True)]
    server.append(f"--response-channel-depth={depth}")
    client[client.index("--rpc-count=16384")] = f"--rpc-count={count}"
    return server, client


def run(binary, observer, job, count, folder):
    server, client = commands(job, count)
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryFile() as log, tempfile.TemporaryFile() as trace:
        if job[-1]:
            trace.truncate(16 + (32 * count + 256) * EVENT.size)
            options = dict(env=dict(env, LD_PRELOAD=str(observer), RX10_TRACE_FD=str(trace.fileno())),
                           pass_fds=(trace.fileno(),))
        else:
            options = dict(env=env)
        with subprocess.Popen([binary, *server[1:]], cwd=folder, stdout=subprocess.PIPE,
                              stderr=log, text=True, **options) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), "server readiness")
                ready = dict(word.split("=", 1) for word in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "local address")
                subprocess.run([binary, *client[1:], "--server_addr=" + addr], cwd=folder, env=env,
                               check=True, stdout=subprocess.DEVNULL, timeout=30)
                require(proc.poll() is None, "server exited")
            finally:
                BENCH["stop"](proc)
        events = parse(trace, count) if job[-1] else None
        metrics = json.loads((folder / "metrics.json").read_text())
    return dict(job=job, ready=ready, commands=[server, client], metrics=metrics, events=events)


def check(row, job, count):
    _, depth, peer, on = job
    require(tuple(row["job"]) == job and tuple(row["commands"]) == commands(job, count), "schedule")
    ready, m, events = row["ready"], row["metrics"], row["events"]
    require(ready["transport"] == peer and ready["compression"] == "identity" and
            ready["response_channel_depth"] == str(depth) and "reply_gap_ms" not in ready, "peer")
    BENCH["validate_metrics"](m)
    require(m["attempted_rpcs"] == m["successful_rpcs"] == m["first_response_samples"] == count and
            m["payload_pattern"] == "zero" and m["payload_validation"] == "length-only" and
            m["payload_request_bytes"] == m["payload_response_bytes"] == 1024, "metrics")
    for key in ("first_response_latency_nanos", "e2e_latency_nanos"):
        hist = m[key]["histogram"]
        require(hist["total_count"] == sum(b["count"] for b in hist["buckets"]) == count, "histogram")
    require(on == (events is not None), "observer")
    if on:
        require(len(events["calls"]) == count and events["reads"] > 0 and events["writes"] > 0, "events")
        require([r[0] for r in events["excerpt"]] == [1, 3], "missing stream excerpt")
        for h, d, writes, changed, moved, frames in events["calls"]:
            require(min(h, d, writes) >= 0 and changed in (0, 1) and moved in (0, 1) and
                    0 < frames and (writes or (d == 0 and not changed)), "stream")


def capture(args):
    require(not os.environ.get("LD_PRELOAD"), "unexpected observer")
    binary = args.build.resolve() / "rpc-bench"
    reference = json.loads((SB / "plaintext/timing.json").read_text())
    def verify():
        info = BENCH["verified_build"](binary.with_name("build.json"), binary, args.source.resolve(),
                                       require_allocation_counts=False)
        require(info["source"] == reference["source"] and not info["allocation_counts"], "build")
        return info
    info = verify()
    count = 128 if args.pilot else 8192
    data = dict(source=info["source"], binary_sha256=info["binary_sha256"], tools=info["tools"],
                observer_src_sha256=hashlib.sha256((HERE / "socket.c").read_bytes()).hexdigest(), workers=2,
                count=count, pilot=args.pilot, cpus=sorted(os.sched_getaffinity(0)), rows=[])
    with tempfile.TemporaryDirectory() as scratch:
        folder = Path(scratch)
        observer = folder / "observer.so"
        subprocess.run(["cc", "-O2", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC", "-pthread",
                        HERE / "socket.c", "-o", observer], check=True)
        data["observer_sha256"] = hashlib.sha256(observer.read_bytes()).hexdigest()
        data["start"] = MATRIX["cpu_stat"]()
        for job in jobs(args.pilot):
            row = run(binary, observer, job, count, folder)
            check(row, job, count)
            data["rows"].append(row)
            if len(data["rows"]) % 8 == 0:
                print("completed block", job[0], flush=True)
        data["end"] = MATRIX["cpu_stat"]()
    require(verify() == info, "build changed")
    with args.out.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), compresslevel=3, mtime=0))


def report(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    count = data["count"]
    reference = json.loads((SB / "plaintext/timing.json").read_text())
    require(data["source"] == reference["source"] and count == (128 if data["pilot"] else 8192), "source")
    print(data["source"]["commit"], data["binary_sha256"], data["cpus"], count * len(data["rows"]),
          "RPCs;", data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    print("block depth server observer first p99 / completion p99 (us), "
          "request to headers / headers to first / request to first p99 (us), "
          "separate writes / switched threads R-H / H-D (%), writes/RPC")
    for row, job in zip(data["rows"], jobs(data["pilot"]), strict=True):
        check(row, job, count)
        fields = [row["metrics"][k]["p99_nanos"] / 1e3
                  for k in ("first_response_latency_nanos", "e2e_latency_nanos")]
        if job[-1]:
            h, d, writes, changed, moved, _ = zip(*row["events"]["calls"])
            fields += [sorted(times)[(99 * count - 1) // 100] / 1e3
                       for times in (h, d, [a + b for a, b in zip(h, d)])]
            fields += [100 * sum(bool(v) for v in col) / count for col in (writes, moved, changed)]
            fields.append(row["events"]["writes"] / count)
        print(*job, *(round(n, 2) for n in fields))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--source", type=Path)
    p.add_argument("--build", type=Path)
    p.add_argument("--pilot", action="store_true")
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    if args.build:
        capture(args)
    report(args.out or HERE / "results.json.gz")
