#!/usr/bin/env python3
"""Collect diagnostic paired codec CPU timings and separate allocation counts."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess

CASES = {
    "empty": 1_000_000,
    "scalars": 200_000,
    "blob_4kib": 30_000,
    "packed_256": 50_000,
    "nested_8": 50_000,
    "nested_64": 10_000,
    "rpc_sparse": 200_000,
    "rpc_mixed": 30_000,
}
PACKED_CASES = {
    "packed_256": CASES["packed_256"],
    "packed_uint64_256": 50_000,
    "packed_sint32_256": 50_000,
    "packed_sint64_256": 50_000,
    **{f"packed_{kind}_{n}": 50_000 if n == 256 else 100_000
       for kind in ("int32", "uint32", "bool") for n in (1, 8, 256)},
}
SHUFFLED_CASES = {
    f"shuffled_{kind}_{n}": 49_152 if n == 256 else 98_304
    for kind, sizes in [
        ("int32", (8, 16, 256)), ("uint32", (8, 16, 256)),
        ("wide", (8, 256)), ("uint64", (256,)), ("sint32", (256,)), ("sint64", (256,)),
    ] for n in sizes
}
SHORT_CASES = {
    **CASES,
    **{f"name_{n}": 100_000 for n in (3, 23, 24, 26, 27, 30, 31, 80)},
    **{f"blob_{n}": 100_000 for n in (8, 32, 33, 34, 35)},
    "envelope": 50_000,
    "nested_2": 50_000,
    "nested_4": 50_000,
    "rpc_path_unicode9": 50_000,
    "rpc_sparse_path": 50_000,
}
OPS = ("parse_owned", "read_all")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_optional(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def write_samples(path, records, summary):
    """Keep one row per timed process, joining separately collected allocation counts."""
    costs = {(s["case"], s["operation"]): s["allocation_per_op"] for s in summary}
    with path.open("w", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(("pair", "case", "operation", "backend", "iterations", "cpu_ns",
                         "wall_ns", "allocations_per_op", "requested_bytes_per_op"))
        for record in records:
            case, op, backend = record["case"], record["operation"], record["backend"]
            samples = record["result"]["samples"]
            alloc = costs[case, op][backend]
            totals = [sum(sample[k] for sample in samples) for k in ("iterations", "cpu_ns", "wall_ns")]
            writer.writerow((record["pair"], case, op, backend, *totals,
                             alloc["allocation_calls"], alloc["requested_bytes"]))


# A build path can change allocator reuse through its command-line length.
# Preserve the actual executable path in the manifest and per-sample command.
ARGV0 = "pbrs-codec-proof"


def run_binary(command):
    return subprocess.run([ARGV0, *command[1:]], executable=command[0], text=True, capture_output=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    suite = parser.add_mutually_exclusive_group()
    suite.add_argument(
        "--packed", action="store_const", dest="cases", const=PACKED_CASES,
        help="compare packed integers and bools at different lengths, including parse plus re-encode",
    )
    suite.add_argument(
        "--shuffled", action="store_const", dest="cases", const=SHUFFLED_CASES,
        help="cycle through 128 permutations of each packed integer input",
    )
    suite.add_argument(
        "--short", action="store_const", dest="cases", const=SHORT_CASES,
        help="compare small strings, bytes and nested messages alongside the larger controls",
    )
    parser.add_argument("--shipping", required=True, type=Path)
    parser.add_argument("--allocations", required=True, type=Path)
    parser.add_argument("--before", nargs=2, type=Path, metavar=("CPU", "COUNTERS"),
                        help="include the previous pbrs build in each randomized pair")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--pairs", type=int, default=5)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--seed", type=int, default=271027)
    args = parser.parse_args()
    cases = args.cases or CASES
    inputs = 128 if cases is SHUFFLED_CASES else 1
    ops = (*OPS, "round_trip") if args.cases else OPS
    if args.pairs < 5 or args.samples < 1:
        parser.error("at least five pairs and one sample are required")
    args.output.mkdir(parents=True, exist_ok=False)
    shipping = args.shipping.resolve()
    allocations = args.allocations.resolve()
    # Each label selects the driver mode and the two matching executables.
    builds = {"pbrs": ("pbrs", shipping, allocations), "prost": ("prost", shipping, allocations)}
    if args.before:
        builds["before"] = ("pbrs", *(path.resolve(strict=True) for path in args.before))
    allowed = sorted(os.sched_getaffinity(0))
    core = allowed[0]
    os.sched_setaffinity(0, {core})
    manifest = {
        "schema": "codec-proof-campaign/1",
        "argv0": ARGV0,
        "qualification": "shared-host diagnostic, not performance leadership",
        "seed": args.seed,
        "pairs": args.pairs,
        "samples_per_process": args.samples,
        "cases": cases,
        "inputs_per_case": inputs,
        "operations": list(ops),
        "cpu": core,
        "allowed_cpus_before_pin": allowed,
        "uname": platform.uname()._asdict(),
        "cpuinfo": read_optional("/proc/cpuinfo"),
        "cgroup_cpu_max": read_optional("/sys/fs/cgroup/cpu.max"),
        "cgroup_cpuset": read_optional("/sys/fs/cgroup/cpuset.cpus.effective"),
        "shipping_sha256": digest(shipping),
        "allocation_sha256": digest(allocations),
        "shipping_binary": str(shipping),
        "allocation_binary": str(allocations),
        "allocation_scope": "Rust allocation and reallocation requests and requested bytes through drop. RSS and retained bytes are unmeasured.",
        "cpu_scope": "CLOCK_PROCESS_CPUTIME_ID through drop. Timing runs with allocation counters disabled.",
        "fixture_scope": "Both peers parse the same borrowed bytes. parse_owned may defer field decoding. read_all visits every populated field and payload byte. round_trip writes fresh owned bytes after parsing.",
        "dedicated_host": False,
    }
    if args.before:
        manifest["before_sha256"] = [digest(path) for path in args.before]
    rng = random.Random(args.seed)
    plan = []
    for pair in range(args.pairs):
        cells = [(case, op) for case in cases for op in ops]
        rng.shuffle(cells)
        for case, op in cells:
            order = list(builds)
            rng.shuffle(order)
            for backend in order:
                plan.append({"pair": pair, "case": case, "operation": op, "backend": backend})
    manifest["plan"] = plan
    (args.output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    fixtures = {}
    records = []
    with (args.output / "raw.jsonl").open("w") as raw:
        for index, entry in enumerate(plan):
            codec, binary, _ = builds[entry["backend"]]
            command = [str(binary), entry["case"], codec, entry["operation"], str(cases[entry["case"]]), str(args.samples)]
            proc = run_binary(command)
            (args.output / f"{index:03d}.stderr").write_text(proc.stderr)
            record = {**entry, "command": command, "returncode": proc.returncode}
            if proc.returncode != 0:
                record["stdout"] = proc.stdout
                raw.write(json.dumps(record) + "\n")
                raw.flush()
                raise RuntimeError(f"probe failed: {command}: {proc.stderr}")
            value = json.loads(proc.stdout)
            assert value["semantic_prechecks"] and not value["allocation_instrumentation"]
            assert value.get("input_count", 1) == inputs
            assert len(value["samples"]) == args.samples
            assert all(s["iterations"] == cases[entry["case"]] for s in value["samples"])
            fingerprint = (value["wire_bytes"], value["wire_fnv1a64"], value["checksum"])
            assert fixtures.setdefault(entry["case"], fingerprint) == fingerprint
            record["result"] = value
            records.append(record)
            raw.write(json.dumps(record) + "\n")
            raw.flush()
            print(f"{index+1}/{len(plan)} {entry}", flush=True)
    allocation_records = []
    for case in cases:
        for op in ops:
            for backend, (codec, _, binary) in builds.items():
                iterations = 1024 if cases is SHUFFLED_CASES else 1000
                command = [str(binary), case, codec, op, str(iterations), "1"]
                proc = run_binary(command)
                assert proc.returncode == 0, (command, proc.stderr)
                result = json.loads(proc.stdout)
                assert result["semantic_prechecks"] and result["allocation_instrumentation"]
                assert result.get("input_count", 1) == inputs
                assert len(result["samples"]) == 1 and result["samples"][0]["iterations"] == iterations
                assert fixtures[case] == (result["wire_bytes"], result["wire_fnv1a64"], result["checksum"])
                allocation_records.append({"case": case, "operation": op, "backend": backend, "command": command, "returncode": proc.returncode, "result": result})
    (args.output / "allocations.json").write_text(json.dumps(allocation_records, indent=2) + "\n")
    summary = []
    for case in cases:
        for op in ops:
            measurements = {}
            cpu = {backend: [] for backend in builds}
            for record in records:
                if record["case"] == case and record["operation"] == op:
                    avg = statistics.mean(s["cpu_ns"] / s["iterations"] for s in record["result"]["samples"])
                    measurements[(record["pair"], record["backend"])] = avg
                    cpu[record["backend"]].append(avg)
            ratios = [measurements[(pair, "pbrs")] / measurements[(pair, "prost")] for pair in range(args.pairs)]
            bootstrap = sorted(statistics.median(rng.choices(ratios, k=len(ratios))) for _ in range(20_000))
            alloc = {}
            for backend in builds:
                item = next(r for r in allocation_records if r["case"] == case and r["operation"] == op and r["backend"] == backend)
                sample = item["result"]["samples"][0]
                alloc[backend] = {name: sample[name] / sample["iterations"] for name in ("allocation_calls", "requested_bytes")}
            summary.append({"case": case, "operation": op, "cpu_ns_per_op_process_means": cpu,
                "cpu_ns_per_op_medians": {backend: statistics.median(values) for backend, values in cpu.items()},
                "paired_cpu_ratios_pbrs_over_prost": ratios,
                "median_paired_ratio": statistics.median(ratios),
                "diagnostic_percentile_bootstrap_95_interval": [bootstrap[499], bootstrap[19499]],
                "interval_warning": "The interval describes this host and configuration only.",
                "allocation_per_op": alloc,
                "wire_bytes": fixtures[case][0], "wire_fnv1a64": fixtures[case][1], "checksum": fixtures[case][2]})
    write_samples(args.output / "samples.csv", records, summary)
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    (args.output / "complete.json").write_text(json.dumps({"complete": True, "processes": len(records), "allocation_processes": len(allocation_records), "semantic_prechecks": True}, indent=2) + "\n")


if __name__ == "__main__":
    main()
