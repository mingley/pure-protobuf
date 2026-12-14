"""Refresh the December 3 matched endpoint experiment at a named revision."""
import argparse
from itertools import groupby
import json
import os
from pathlib import Path
import platform
import runpy
from types import SimpleNamespace

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("revision", help="full SHA of the clean checkout in the current directory")
parser.add_argument("build", type=Path, help="output from scripts/build-rpc-bench.py")
parser.add_argument("output", type=Path, help="new directory for per-cell logs, plaintext and TLS results")
parser.add_argument("--allocations", action="store_true")
args = parser.parse_args()
bench = runpy.run_path("scripts/grpc-load-smoke.py")
matrix = runpy.run_path("docs/evidence/grpc-matched-endpoints-20261203/run.py")
binary = args.build.resolve() / "rpc-bench"


def verify_build():
    info = bench["verified_build"](binary.with_name("build.json"), binary, Path.cwd(),
                                   require_allocation_counts=args.allocations)
    if info["source"]["commit"] != args.revision or info["allocation_counts"] != args.allocations:
        raise ValueError("incorrect revision or allocator mode")
    return info


def handshake(directory, side, transport, tls):
    prefix = f"TLS_{side.upper()} "
    lines = (directory / f"{side}.stderr").read_text().splitlines()
    observed = [json.loads(s[len(prefix):]) for s in lines if s.startswith(prefix)]
    expected = {"version": "TLSv1.3", "cipher": "TLS13_AES_128_GCM_SHA256", "alpn": "h2"}
    # The public Tonic service does not emit the native handshake observer record.
    if observed != ([expected] if tls and transport == "native" else []):
        raise ValueError(f"{directory}: unexpected {side} handshakes {observed}")
    return observed


if os.environ.get("LD_PRELOAD"):
    parser.error("run without external instrumentation")
info = verify_build()
args.output.mkdir(parents=True, exist_ok=False)
result = {
    "mode": "allocations" if args.allocations else "timing",
    "source": info["source"], "tools": info["tools"], "binary_sha256": info["binary_sha256"],
    "cargo_command": info["command"], "kernel": platform.release(),
    "cpu_model": next(line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                      if line.startswith("model name")),
    "affinity": sorted(os.sched_getaffinity(0)), "clock_ticks_per_second": os.sysconf("SC_CLK_TCK"),
    "cpu_quota_period": Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
    "cgroup_start": matrix["cpu_stat"](),
}


def measure(index, run, tls):
    block, shape, messages, client, server, _, _, count = run
    options = SimpleNamespace(binary=binary, duration=15, allocation_counts=args.allocations,
                              source_checkout=Path.cwd(), rpc_count=count)
    cell = dict(workload, tls=tls, pair=(client, "prost", server, "prost"), shape=shape, repeat=block,
                stream_messages=messages)
    directory = args.output / f"cell-{index:03d}"
    report = bench["run_cell"](options, cell, directory)
    if not report["passed"]:
        raise RuntimeError(f"{directory}: {report.get('error')}")
    ready, = [line for line in (directory / "server.stdout").read_text().splitlines()
              if line.startswith("READY ")]
    fields = dict(s.split("=", 1) for s in ready.split()[1:])
    expected = dict(transport=server, response_channel_depth="8", compression="identity",
                    payload_pattern="zero", payload_validation="length-only")
    metrics = report["metrics"]
    if (not expected.items() <= fields.items() or metrics["payload_request_bytes"] != 1024
            or metrics["payload_response_bytes"] != 1024 or metrics["payload_pattern"] != "zero"
            or metrics["payload_validation"] != "length-only"):
        raise ValueError(f"{directory}: unexpected work")
    outcomes = {k: v for k, v in metrics.items()
                if k.endswith("_rpcs") or k in ("timeouts", "queue_overflows", "status_errors")}
    dist = metrics["e2e_latency_nanos"]
    row = dict(tls=tls, block=block + 1, client=client, server=server, shape=shape, rpc_count=count,
               outcomes=outcomes, samples=dist["histogram"]["total_count"],
               client_tls=handshake(directory, "client", client, tls),
               server_tls=handshake(directory, "server", server, tls))
    if row["samples"] != count:
        raise ValueError(f"{directory}: missing latency samples")
    if args.allocations:
        row["allocations"] = report["allocation_totals"]
    else:
        row.update(qps=metrics["throughput_qps"], duration_ns=metrics["duration_nanos"],
                   p50_ns=dist["p50_nanos"], p99_ns=dist["p99_nanos"],
                   client_cpu_s=report["client_lifetime_cpu_seconds"],
                   server_cpu_s=report["server_cpu_during_client_seconds"])
    return row


workload = dict(payload_bytes=1024, compression="identity", connections=1, in_flight=8)
runs = matrix["endpoint_runs"](args.allocations, binary)
profiles = {}
index = 0
for block, group in groupby(runs, key=lambda run: run[0]):
    block_runs = list(group)
    for tls in ((False, True) if block % 2 == 0 else (True, False)):
        name = "tls" if tls else "plaintext"
        spec = dict(workload, tls=tls, codec="prost", workers=2, stream_messages=4, response_channel_depth=8)
        rows = profiles.setdefault(name, dict(result, workload=spec, cells=[]))["cells"]
        for run in block_runs:
            rows.append(measure(index, run, tls))
            index += 1
        print(name, "block", block + 1, "complete", flush=True)
end = matrix["cpu_stat"]()
if verify_build() != info:
    raise ValueError("build changed during measurement")
for name, profile in profiles.items():
    profile["cgroup_end"] = end
    dest = args.output / name
    dest.mkdir()
    (dest / (profile["mode"] + ".json")).write_text(json.dumps(profile, indent=2) + "\n")
    print(name, sum(row["rpc_count"] for row in profile["cells"]), "successful RPCs")
