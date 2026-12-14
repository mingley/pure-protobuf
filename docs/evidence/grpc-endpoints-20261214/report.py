"""Validate the four-way measurements and print the paired comparisons from the repo root."""
import argparse
import gzip
import json
import math
from pathlib import Path
import runpy
import subprocess
import sys

ARCHIVE = Path("docs/evidence")
MATRIX = ARCHIVE / "grpc-matched-endpoints-20261203"
SUMMARY = MATRIX / "summary.py"
read = runpy.run_path(str(SUMMARY))["read"]
schedule = runpy.run_path(str(MATRIX / "run.py"))["endpoint_runs"]
closed = runpy.run_path("scripts/grpc-load-smoke.py")["validate_metrics"]
paced = runpy.run_path(str(ARCHIVE / "grpc-client-four-reply-20261211/report.py"))
step = runpy.run_path("bench/stack-matrix/scenarios/extended_cells.py")["step_from_metrics"]
HANDSHAKE = {"version": "TLSv1.3", "cipher": "TLS13_AES_128_GCM_SHA256", "alpn": "h2"}


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def check_rows(data, tls, allocations):
    workload = dict(tls=tls, payload_bytes=1024, compression="identity", connections=1,
                    in_flight=8, workers=2, stream_messages=4, response_channel_depth=8, codec="prost")
    check(data["workload"] == workload, "workload mismatch")
    jobs = schedule(allocations, None)
    for row, job in zip(data["cells"], jobs, strict=True):
        block, shape, _, client, server, _, _, count = job
        check((row["block"], row["shape"], row["client"], row["server"], row["rpc_count"]) ==
              (block + 1, shape, client, server, count), "unexpected endpoint schedule")
        check(row["tls"] is tls, "unexpected TLS mode")
        for side in ("client", "server"):
            expected = [HANDSHAKE] if tls and row[side] == "native" else []
            check(row[side + "_tls"] == expected, f"{side} handshake mismatch")
        closed(row["outcomes"])
        check(row["outcomes"]["successful_rpcs"] == row["samples"] == count, "population mismatch")
        if allocations:
            for side in ("client", "server"):
                stats = row["allocations"][side]
                check(stats["scope"] == "process_since_main" and stats["includes_reallocations"] is True
                      and stats["requested_bytes"] >= stats["allocations"] > 0, "invalid allocator totals")
        else:
            check(0 < row["p50_ns"] <= row["p99_ns"] <= row["duration_ns"], "invalid latency")
            check(math.isclose(row["qps"], count * 1e9 / row["duration_ns"]), "throughput mismatch")
            check(min(row["client_cpu_s"], row["server_cpu_s"]) > 0, "missing process CPU")


def check_rates(data, varying, binary):
    check(data["vary"] == varying and data["mode"] == "timing", "wrong endpoint or mode")
    check(data["client_sha256"] == data["server_sha256"] == binary, "wrong timing build")
    check(data["driver_sha256"] == paced["DRIVER_HASH"] and not data["hooks_sha256"], "changed driver")
    check((data["workers"], data["client_cpu"], data["server_cpu"]) == (2, 1, 4), "CPU budget")
    results = []
    for row, job in zip(data["cells"], paced["schedule"]("timing"), strict=True):
        check(tuple(row[k] for k in ("role", "block", "rate", "requested", "gap_ms", "mode")) == job,
              "unexpected arrival schedule")
        check(not row["client_hooks"] and not row["server_hooks"], "instrumented timing")
        paced["verify_call"](row, check, vary=varying)
        metrics = row["metrics"]
        check("first_unoffered_ns" not in metrics, "incomplete schedule")
        results.append((row, step(row["rate"], metrics)))
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, nargs="?", default=Path(__file__).resolve().parent)
    folder = parser.parse_args().folder
    reference = {}
    for profile in ("plaintext", "tls"):
        paths = [folder / profile / f"{mode}.json" for mode in ("timing", "allocations")]
        for path, mode, blocks, counts in zip(paths, ("timing", "allocations"), (4, 2), ([16384], [1024, 2048])):
            data, _ = read(path, mode, blocks, counts)
            check_rows(data, profile == "tls", mode == "allocations")
            for key in ("source", "tools", "kernel", "cpu_model", "affinity", "cpu_quota_period"):
                check(reference.setdefault(key, data[key]) == data[key], f"changed {key}")
            sha = data["binary_sha256"]
            check(reference.setdefault(mode, sha) == sha, f"changed {mode} binary")
            throttled = data["cgroup_end"]["nr_throttled"] - data["cgroup_start"]["nr_throttled"]
            successes = sum(r["rpc_count"] for r in data["cells"])
            print(data["source"]["commit"], profile, mode, successes, "successful RPCs,", throttled, "throttles")
        sys.stdout.flush()
        subprocess.run([sys.executable, "-B", str(SUMMARY), "--timing", str(paths[0]),
                        "--allocations", str(paths[1])], check=True)
    print("\nChanged endpoint, block, transport, offered/s, successful, rejected, lag p50 µs, "
          "completion p50/p99 µs, scheduling check")
    for varying in ("client", "server"):
        data = json.loads(gzip.decompress((folder / f"rate-{varying}.json.gz").read_bytes()))
        for row, result in check_rates(data, varying, reference["timing"]):
            print(varying, row["block"], row["role"], row["rate"], result["successful"], result["rejected"],
                  *(round(result[k] * 1e6, 1) for k in ("lag_p50_s", "p50_s", "p99_s")),
                  result["schedule_lag_status"])


if __name__ == "__main__":
    main()
