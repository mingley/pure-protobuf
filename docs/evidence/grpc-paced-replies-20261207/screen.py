"""Replay the paced server-stream control on Linux with a verified rpc-bench binary."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import runpy
import selectors
import subprocess

SOURCE = "66340c3021f9217a228f3f4fc051461b5f2f30b0"
COMMON = ["--codec=prost", "--req-bytes=1024", "--resp-bytes=1024",
          "--payload-pattern=noise", "--payload-seed=7", "--compression=identity"]
CLIENT = ["load", "--transport=native", "--shape=server_stream", "--stream-msgs=4",
          "--connections=1", "--max-in-flight=32", "--distribution=constant",
          "--rate=200", "--rpc-count=512", "--duration-secs=5", "--first-response-latency"]
CGROUP = Path("/sys/fs/cgroup")


def order():
    for pair in range(3):
        for gap in ((0, 10) if pair % 2 == 0 else (10, 0)):
            servers = ("native", "tonic") if (pair + int(gap != 0)) % 2 == 0 else ("tonic", "native")
            for server in servers:
                yield {"pair": pair + 1, "gap_ms": gap, "server": server}


def now():
    return datetime.now(timezone.utc).isoformat()


def put(path, value):
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps(value, indent=2) + "\n")
    temp.replace(path)


def cpu_stats():
    return {k: int(v) for k, v in (line.split() for line in (CGROUP / "cpu.stat").read_text().splitlines())}


def server_ticks(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def client_cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def run_cell(binary, spec, dest):
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server_args = [str(binary), "load-server", "--port=0", f"--transport={spec['server']}",
                   f"--reply-gap-ms={spec['gap_ms']}", *COMMON]
    result = {"server_argv": server_args, "started_utc": now()}
    with (dest / "server.stderr").open("w") as server_err, subprocess.Popen(
            server_args, env=env, stdout=subprocess.PIPE, stderr=server_err, text=True) as server:
        try:
            with selectors.DefaultSelector() as watcher:
                watcher.register(server.stdout, selectors.EVENT_READ)
                if not watcher.select(timeout=10):
                    raise TimeoutError("server readiness")
                line = server.stdout.readline().strip()
            result["ready"] = line
            if not line.startswith("READY "):
                raise RuntimeError(f"unexpected server startup {line!r}")
            ready = dict(field.split("=", 1) for field in line.split()[1:])
            expected = {"transport": spec["server"], "payload_validation": "full-body",
                        "payload_pattern": "noise", "payload_seed": "7",
                        "payload_request_bytes": "1024", "payload_response_bytes": "1024",
                        "compression": "identity"}
            if any(ready.get(k) != v for k, v in expected.items()) or int(ready.get("reply_gap_ms", 0)) != spec["gap_ms"]:
                raise ValueError(f"server options mismatch {line}")
            report = dest / "rpc.json"
            args = [str(binary), *CLIENT, *COMMON, f"--output={report}", f"--server_addr={ready['addr']}"]
            result["client_argv"] = args
            with (dest / "client.stdout").open("w") as out, (dest / "client.stderr").open("w") as err:
                # Only the client is reaped between these two RUSAGE_CHILDREN readings.
                before = cpu_stats()
                ticks, cpu = server_ticks(server.pid), client_cpu()
                client = subprocess.run(args, check=False, env=env, stdout=out, stderr=err, timeout=15)
                result["client_cpu_seconds"] = round(client_cpu() - cpu, 6)
                result["server_cpu_ticks"] = server_ticks(server.pid) - ticks
                after = cpu_stats()
                result["cgroup_cpu_delta"] = {k: after[k] - v for k, v in before.items()}
            result["client_exit"] = client.returncode
            if server.poll() is not None:
                raise RuntimeError(f"server exited early with {server.returncode}")
            metrics = json.loads(report.read_text())
            expected = {"payload_validation": "full-body", "payload_pattern": "noise", "payload_seed": 7,
                        "payload_request_bytes": 1024, "payload_response_bytes": 1024}
            if any(metrics.get(k) != v for k, v in expected.items()):
                raise ValueError("client payload settings mismatch")
            if client.returncode not in (0, 1):
                raise RuntimeError(f"load client exit {client.returncode}")
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as exc:
            result["harness_error"] = str(exc)
        finally:
            server.terminate()
            try:
                server.wait(timeout=3)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
    result["ended_utc"] = now()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "build", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--cpus", default="0,1", help="shared logical CPUs for both endpoints")
    args = parser.parse_args()
    source, build, out = (p.resolve() for p in (args.source, args.build, args.out))
    validate = runpy.run_path(str(source / "scripts/build-rpc-bench.py"))["validate_record"]
    binary = build / "rpc-bench"
    record = validate(build / "build.json", binary)
    if record["source"]["commit"] != SOURCE or record["allocation_counts"] is not False:
        raise ValueError("expected the pinned shipping build without allocation counting")
    cpus = {int(i) for i in args.cpus.split(",")}
    if not cpus.issubset(os.sched_getaffinity(0)):
        raise ValueError("requested CPU outside allowed affinity")
    os.sched_setaffinity(0, cpus)
    out.mkdir(parents=True, exist_ok=False)
    plan = list(order())
    host = {"platform": platform.platform(), "affinity": sorted(os.sched_getaffinity(0)),
            "model": next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                           if line.startswith("model name")), None),
            "server_ticks_per_second": os.sysconf("SC_CLK_TCK"), "tokio_worker_threads": 2,
            "cpu_quota": (CGROUP / "cpu.max").read_text().strip()}
    result = {"source": record["source"], "tools": record["tools"], "binary_sha256": record["binary_sha256"],
              "runner_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
              "allocation_counts": False, "host": host, "plan": plan, "cells": []}
    put(out / "build.json", record)
    put(out / "screen.json", result)
    for n, spec in enumerate(plan, 1):
        dest = out / f"{n:02d}-{spec['server']}-{spec['gap_ms']}ms"
        dest.mkdir()
        cell = run_cell(binary, spec, dest)
        result["cells"].append({**spec, "dir": dest.name, **cell})
        put(out / "screen.json", result)
        print(dest.name, cell.get("harness_error", f"exit {cell.get('client_exit')}"), flush=True)
    # Self-contained copy of every raw RPC report for checking in as one file.
    for cell in result["cells"]:
        path = out / cell["dir"] / "rpc.json"
        cell["rpc"] = json.loads(path.read_text()) if path.exists() else None
    (out / "cells.json").write_text(json.dumps(result, separators=(",", ":")) + "\n")
    return int(any(c.get("harness_error") or c["client_exit"] != 0 for c in result["cells"]))


if __name__ == "__main__":
    raise SystemExit(main())
