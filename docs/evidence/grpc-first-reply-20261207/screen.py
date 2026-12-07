"""Replay the 500 RPC/s first-response screen using a clean, frozen candidate build."""
import argparse
import json
import os
from pathlib import Path
import resource
import runpy
import selectors
import subprocess
import tempfile

SOURCE = "9b3b3377510308e7a9838d18788765a36aaaaf6b"
COMMON = ["--codec=prost", "--req-bytes=1024", "--resp-bytes=1024",
          "--payload-pattern=zero", "--compression=identity"]
CLIENT = ["load", "--transport=native", "--shape=server_stream", "--stream-msgs=4",
          "--connections=1", "--max-in-flight=8", "--distribution=constant",
          "--rate=500", "--rpc-count=2000", "--duration-secs=5", "--first-response-latency"]
COUNTS = ["offered_rpcs", "dispatched_rpcs", "completed_rpcs", "successful_rpcs",
          "failed_rpcs", "timeouts", "queue_overflows", "unstarted_rpcs", "unfinished_rpcs"]
TIMES = ["first_response_latency_nanos", "e2e_latency_nanos", "service_latency_nanos"]


def server_cpu_ticks(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def children_cpu_seconds():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def cell(binary, peer, dest):
    # Only the client exits during the getrusage interval.
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with subprocess.Popen([binary, "load-server", "--port=0", f"--transport={peer}", *COMMON],
                          env=env, stdout=subprocess.PIPE, text=True) as server:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(server.stdout, selectors.EVENT_READ)
                if not ready.select(timeout=10):
                    raise TimeoutError("server readiness")
                line = server.stdout.readline()
            if not line.startswith("READY "):
                raise RuntimeError(f"invalid server readiness: {line}")
            addr = next(word[5:] for word in line.split() if word.startswith("addr="))
            before_ticks = server_cpu_ticks(server.pid)
            before_client = children_cpu_seconds()
            client = subprocess.run([binary, *CLIENT, *COMMON, f"--output={dest}", f"--server_addr={addr}"],
                           env=env, check=False, timeout=15, stdout=subprocess.DEVNULL)
            client_cpu = children_cpu_seconds() - before_client
            server_ticks = server_cpu_ticks(server.pid) - before_ticks
            if server.poll() is not None:
                raise RuntimeError("server exited during load")
        finally:
            server.terminate()
    m = json.loads(dest.read_text())
    if m["payload_validation"] != "length-only":
        raise ValueError("unexpected payload validation")
    if client.returncode not in (0, 1) or (client.returncode and not any(m[k] for k in COUNTS[4:])):
        raise RuntimeError(f"unexpected load exit {client.returncode}")
    return {"server": peer, "client_exit": client.returncode, **{key: m[key] for key in COUNTS},
            "first_response_samples": m["first_response_samples"], "status_errors": m["status_errors"],
            **{key: {p: m[key][p] for p in ("p50_nanos", "p99_nanos")} for key in TIMES},
            "scheduling_lag_nanos": {p: m["scheduling_lag_nanos"][p] for p in ("p50", "p99")},
            "duration_nanos": m["duration_nanos"], "throughput_qps": m["throughput_qps"],
            "client_cpu_seconds": round(client_cpu, 6), "server_cpu_ticks": server_ticks}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "build", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    build = args.build.resolve()
    verifier = runpy.run_path(str(args.source.resolve() / "scripts/build-rpc-bench.py"))
    record = verifier["validate_record"](build / "build.json", build / "rpc-bench")
    if record["source"]["commit"] != SOURCE or record["allocation_counts"]:
        raise ValueError("expected an uninstrumented candidate build")
    results = {"source": record["source"], "tools": record["tools"],
               "binary_sha256": record["binary_sha256"], "allocation_counts": False,
               "server_ticks_per_second": os.sysconf("SC_CLK_TCK"), "cells": []}
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(5):
            pair = ("native", "tonic") if i % 2 == 0 else ("tonic", "native")
            for peer in pair:
                data = cell(str(build / "rpc-bench"), peer, Path(tmp) / f"{i}-{peer}.json")
                results["cells"].append(dict(pair=i + 1, **data))
                args.output.write_text(json.dumps(results, indent=2) + "\n")
                print(i + 1, peer, data["successful_rpcs"], flush=True)


if __name__ == "__main__":
    main()
