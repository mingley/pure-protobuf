"""Swap one warmed gRPC endpoint at fixed open-loop arrival rates on separate cores."""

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
CLIENT_CPU, SERVER_CPU, WORKERS = 1, 4, 2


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
    server_role, client_role = ("tonic", role) if args.vary == "client" else (role, "native")
    common = ["--codec=prost", "--compression=identity", "--req-bytes=1024", "--resp-bytes=1024",
              "--payload-pattern=noise", "--payload-seed=7"]
    env = dict(os.environ, TOKIO_WORKER_THREADS=str(WORKERS))
    server_env = dict(env)
    counters = root / "alloc"
    # The original 'alloc' capture was a single-rate server sample. The
    # endpoint-specific modes cover the full counterbalanced schedule.
    count_server = mode in ("alloc", "alloc-server")
    count_client = mode == "alloc-client"
    if count_server or count_client:
        counters.write_bytes(bytes(16))
    if count_server:
        server_env.update(LD_PRELOAD=str(args.hooks / "allocation_count.so"), RPC_WINDOW_ALLOCS=str(counters))
    server_command = ["taskset", "-c", str(SERVER_CPU), str(args.server), "load-server", "--port=0",
                      "--transport="+server_role, "--response-channel-depth=8", f"--reply-gap-ms={gap}", *common]
    server = subprocess.Popen(
        server_command,
        env=server_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        ready = server.stdout.readline().strip()
        assert ready.startswith("READY "), ready
        fields = dict(z.split("=", 1) for z in ready.split()[1:])
        for k,v in {"transport":server_role,"payload_validation":"full-body","payload_pattern":"noise",
                    "payload_seed":"7","payload_request_bytes":"1024","payload_response_bytes":"1024",
                    "response_channel_depth":"8","compression":"identity"}.items():
            assert fields[k] == v, (k, fields)
        assert int(fields.get("reply_gap_ms",0)) == gap
        window = root / "cpu"
        if mode != "timing":
            env.update(LD_PRELOAD=str(args.hooks / "wire_cpu.so"), RPC_WINDOW_FILE=str(window),
                       RPC_WINDOW_SERVER_PID=str(server.pid), RPC_WINDOW_PORT=fields["addr"].split(":")[-1],
                       RPC_WINDOW_WARMUP=str(warm), RPC_WINDOW_OFFERED=str(calls))
            if count_server or count_client:
                env["RPC_WINDOW_ALLOCS"] = str(counters)
            if count_client:
                env["LD_PRELOAD"] += ":" + str(args.hooks / "allocation_count.so")
        command = ["taskset", "-c", str(CLIENT_CPU), str(args.client), "load", "--transport="+client_role, *common,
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
                   server_ready=fields, server_args=server_command[4:], client_args=command[4:-1],
                   server_hooks=hook_names(server_env), client_hooks=hook_names(env),
                   begin_ns=begin, end_ns=end, client_exit=client.returncode, stderr=client.stderr.strip(),
                   cgroup={k:c1[k]-v for k,v in c0.items()},
                   cpu_ticks={k:[y-x for x,y in zip(v,h1[k])] for k,v in h0.items()}, metrics=metrics)
        if mode != "timing":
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


def hook_names(env):
    return [Path(name).name for name in env.get("LD_PRELOAD", "").split(":") if name]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for k in ("server", "client", "out"):
        parser.add_argument("--"+k, required=True, type=Path)
    parser.add_argument("--hooks", default=Path.cwd(), type=Path)
    parser.add_argument("--vary", choices=["server", "client"], default="server",
                        help="swap servers with a native client, or clients with a Tonic server")
    parser.add_argument("--mode", choices=["smoke","timing","cpu","alloc","alloc-client","alloc-server"], required=True)
    args = parser.parse_args()
    if os.environ.get("LD_PRELOAD") or os.environ.get("RPC_WINDOW_ALLOCS"):
        parser.error("start with uninstrumented processes")
    if not {CLIENT_CPU, SERVER_CPU} <= os.sched_getaffinity(0):
        parser.error("this schedule requires CPUs 1 and 4")
    args.hooks = args.hooks.resolve()
    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    hooks = [] if args.mode == "timing" else ["wire_cpu.so"]
    if args.mode not in ("timing", "cpu"):
        hooks.append("allocation_count.so")
    doc = dict(server_sha256=digest(args.server), client_sha256=digest(args.client),
               driver_sha256=digest(Path(__file__)), hooks_sha256={k:digest(args.hooks / k) for k in hooks},
               vary=args.vary, mode=args.mode, workers=WORKERS, client_cpu=CLIENT_CPU, server_cpu=SERVER_CPU,
               machine={k:v for k,v in platform.uname()._asdict().items() if k != "node"},
               quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
               allowed=sorted(os.sched_getaffinity(0)), clock_ticks_per_second=os.sysconf("SC_CLK_TCK"),
               topology={i:{k:Path(f"/sys/devices/system/cpu/cpu{i}/topology/{k}").read_text().strip()
                            for k in ["core_id","physical_package_id","thread_siblings_list"]}
                         for i in [CLIENT_CPU, SERVER_CPU]},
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
