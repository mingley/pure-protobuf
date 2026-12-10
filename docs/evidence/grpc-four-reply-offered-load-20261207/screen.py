"""Compare warmed native/Tonic servers at fixed open-loop arrival rates on separate cores."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import time


BURST_RATES = (2000, 8000, 16000, 32000)
ROLES = ("native", "tonic")


def schedule(mode):
    if mode == "smoke":
        return [(role, 0, 1000, 256, 0, "alloc") for role in ROLES]
    if mode == "alloc":
        return [(role, 1, 8000, 2048, 0, mode) for role in ROLES]

    jobs = []
    for block in (1, 2):
        rates = BURST_RATES if block == 1 else reversed(BURST_RATES)
        for rate in rates:
            roles = ROLES if (BURST_RATES.index(rate) + block) % 2 else reversed(ROLES)
            jobs.extend((role, block, rate, 4096, 0, mode) for role in roles)
    jobs.extend((role, 1, 200, 128, 10, mode) for role in ROLES)
    return jobs


def warmup_calls(gap):
    return 32 if gap == 0 else 8


def stats(path):
    return {k: int(v) for k, v in (line.split() for line in Path(path).read_text().splitlines())}


def host_cpus():
    return {cols[0]: list(map(int, cols[1:])) for line in Path("/proc/stat").read_text().splitlines()
            if (cols := line.split())[0] in {"cpu1", "cpu4"}}


def capture(args, role, block, rate, calls, gap, mode, root):
    warm = warmup_calls(gap)
    common = ["--codec=prost", "--compression=identity", "--req-bytes=1024", "--resp-bytes=1024",
              "--payload-pattern=noise", "--payload-seed=7"]
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server_env = dict(env)
    counters = root / "alloc"
    if mode == "alloc":
        counters.write_bytes(bytes(16))
        server_env.update(LD_PRELOAD=str(args.hooks / "allocation_count.so"), RPC_WINDOW_ALLOCS=str(counters))
    server = subprocess.Popen(
        ["taskset", "-c", "4", str(args.server), "load-server", "--port=0", "--transport="+role,
         "--response-channel-depth=8", f"--reply-gap-ms={gap}", *common],
        env=server_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        ready = server.stdout.readline().strip()
        assert ready.startswith("READY "), ready
        fields = dict(z.split("=", 1) for z in ready.split()[1:])
        for k,v in {"transport":role,"payload_validation":"full-body","payload_pattern":"noise",
                    "payload_seed":"7","payload_request_bytes":"1024","payload_response_bytes":"1024",
                    "response_channel_depth":"8","compression":"identity"}.items():
            assert fields[k] == v, (k, fields)
        assert int(fields.get("reply_gap_ms",0)) == gap
        window = root / "cpu"
        if mode in {"cpu", "alloc"}:
            env.update(LD_PRELOAD=str(args.hooks / "wire_cpu.so"), RPC_WINDOW_FILE=str(window),
                       RPC_WINDOW_SERVER_PID=str(server.pid), RPC_WINDOW_PORT=fields["addr"].split(":")[-1],
                       RPC_WINDOW_WARMUP=str(warm), RPC_WINDOW_OFFERED=str(calls))
            if mode == "alloc":
                env["RPC_WINDOW_ALLOCS"] = str(counters)
        command = ["taskset", "-c", "1", str(args.client), "load", "--transport=native", *common,
                   "--shape=server_stream", "--stream-msgs=4", "--connections=1", "--max-in-flight=32",
                   "--distribution=constant", f"--rate={rate}", f"--rpc-count={calls}", "--duration-secs=15",
                   "--timeout-secs=2", f"--warmup-rpcs={warm}", "--first-response-latency",
                   "--server_addr="+fields["addr"], "--output="+str(root/"report")]
        begin = time.time_ns()
        c0, h0 = stats("/sys/fs/cgroup/cpu.stat"), host_cpus()
        client = subprocess.run(command, env=env, capture_output=True, text=True, timeout=22)
        c1, h1 = stats("/sys/fs/cgroup/cpu.stat"), host_cpus()
        end = time.time_ns()
        metrics = json.loads((root / "report").read_bytes())
        ok = metrics["successful_rpcs"]
        assert metrics["offered_rpcs"] == calls and metrics["warmup_successful_rpcs"] == warm
        assert metrics["first_response_samples"] == ok
        assert metrics["payload_validation"] == "full-body" and metrics["payload_pattern"] == "noise"
        row = dict(mode=mode, block=block, role=role, rate=rate, gap_ms=gap, warm=warm, requested=calls,
                   begin_ns=begin, end_ns=end, client_exit=client.returncode, stderr=client.stderr.strip(),
                   cgroup={k:c1[k]-v for k,v in c0.items()},
                   cpu_ticks={k:[y-x for x,y in zip(v,h1[k])] for k,v in h0.items()}, metrics=metrics)
        if mode in {"cpu", "alloc"}:
            lines = [list(map(int,line.split())) for line in window.read_text().splitlines()]
            sockets, terminal = lines[0]
            marks = lines[1:]
            assert sockets == 1 and terminal == warm+ok, (sockets,terminal,warm,ok)
            assert marks and marks[0][0] == warm and len(marks) >= 2, marks
            assert 0 <= terminal - marks[-1][0] < 128
            row.update(selected_sockets=sockets,trailing_headers=terminal,marks=marks)
        return row
    finally:
        server.terminate()
        server.wait(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for k in ("server", "client", "out"):
        parser.add_argument("--"+k, required=True, type=Path)
    parser.add_argument("--hooks", default=Path.cwd(), type=Path)
    parser.add_argument("--mode", choices=["smoke","timing","cpu","alloc"], required=True)
    args = parser.parse_args()
    args.hooks = args.hooks.resolve()
    doc = dict(server_sha256=hashlib.sha256(args.server.read_bytes()).hexdigest(),
               client_sha256=hashlib.sha256(args.client.read_bytes()).hexdigest(),
               machine=platform.uname()._asdict(), quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
               allowed=sorted(os.sched_getaffinity(0)), clock_ticks_per_second=os.sysconf("SC_CLK_TCK"),
               topology={i:{k:Path(f"/sys/devices/system/cpu/cpu{i}/topology/{k}").read_text().strip()
                            for k in ["core_id","physical_package_id","thread_siblings_list"]} for i in [1,4]},
               cells=[])
    for job in schedule(args.mode):
        with tempfile.TemporaryDirectory() as tmp:
            row = capture(args,*job,Path(tmp))
        doc["cells"].append(row)
        m = row["metrics"]
        print(*job, m["successful_rpcs"],m["queue_overflows"],m["e2e_latency_nanos"]["p99_nanos"],flush=True)
        args.out.write_bytes(gzip.compress(json.dumps(doc,separators=(",",":")).encode(),mtime=0))


if __name__=="__main__":
    main()
