"""Validate the complete paired capture and display each block independently."""

import argparse
import gzip
import json
from pathlib import Path

import capture
from capture import HERE, digest, report

ARCHIVE = {
    "base": "acadfb9eecd256d6a7a0ebd69f2f5973eef8e158c1e4308dc5287244e7d6cd79",
    "server": "76bab30215b1d43bcd0143fef6046c71b9d2bac320567df1b6bcec5a5aa34591",
    **report.HOOKS,
}


def verify(doc, binaries=ARCHIVE):
    if (doc["binaries"] != binaries or doc["driver"] != report.DRIVER_HASH or
            doc["capture"] != digest(HERE / "capture.py") or
            doc["producer_patch"] != digest(HERE / "producer.patch")):
        raise ValueError("wrong binaries, driver or patch")
    cores = doc["topology"]
    if (doc["workers"] != 2 or doc["cores"] != [1, 4] or not {1, 4} <= set(doc["allowed"]) or
            set(cores) != {"1", "4"} or cores["1"][:2] == cores["4"][:2]):
        raise ValueError("expected two workers per process on distinct cores")
    cells = doc["cells"]
    for i, (row, job) in enumerate(zip(cells, capture.schedule(), strict=True), 1):
        def check(ok, reason):
            if not ok:
                raise ValueError(f"cell {i}: {reason}")

        *slot, inline = job
        check([row[k] for k in ("role", "block", "rate", "requested", "gap_ms", "mode")] == slot,
              "wrong schedule slot")
        check(row["server_ready"]["inline_enabled"] == str(inline).lower(), "wrong producer")
        report.verify_call(row, check, vary="server")
        m = row["metrics"]
        service = m["service_latency_nanos"]
        check(service["histogram"]["total_count"] == m["successful_rpcs"] and
              0 <= service["p50_nanos"] <= service["p99_nanos"] <= service["max_nanos"] and
              all(service[q] <= m["e2e_latency_nanos"][q] for q in ("p50_nanos", "p99_nanos", "max_nanos")),
              "post-dispatch latency")
        mode = row["mode"]
        hooks = [] if mode == "timing" else [report.WIRE]
        if mode == "alloc-client":
            hooks.append(report.ALLOC)
        check(row["client_hooks"] == hooks and
              row["server_hooks"] == ([report.ALLOC] if mode == "alloc-server" else []), "wrong hooks")
        if mode == "timing":
            check("marks" not in row, "instrumented timing")
        else:
            report.verify_window(row, check)
        if row["gap_ms"]:
            check(m["successful_rpcs"] == row["requested"] and
                  m["first_response_latency_nanos"]["p99_nanos"] < m["e2e_latency_nanos"]["p50_nanos"],
                  "missing paced delivery")
    return cells


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=HERE / "cells.json.gz")
    parser.add_argument("--build", type=Path, help="check against a local rebuild")
    args = parser.parse_args()
    data = json.loads(gzip.decompress(args.results.read_bytes()))
    cells = verify(data, capture.pins(args.build) if args.build else ARCHIVE)
    for mode in report.MODES:
        label = {"timing": "success/s lag_ms_p50 p99 first_ms_p50 p99 end_ms_p50 p99 budget service_ms_p99",
                 "cpu": "covered client_us server_us client_pct server_pct"}.get(mode, "covered allocs bytes")
        print(mode, "block server producer gap_ms offered/s ok/offered rejected throttles", label)
        for row in cells:
            if row["mode"] != mode:
                continue
            m = row["metrics"]
            producer = "inline" if row["server_ready"]["inline_enabled"] == "true" else "spawn"
            if mode == "timing":
                values = [*report.timing(row), f'{m["service_latency_nanos"]["p99_nanos"] / 1e6:.3f}']
            else:
                values = report.costs(row)
            print(row["block"], row["role"], "paced-spawn" if row["gap_ms"] else producer,
                  row["gap_ms"], row["rate"], f'{m["successful_rpcs"]}/{row["requested"]}',
                  m["queue_overflows"], row["cgroup"]["nr_throttled"], *values)


if __name__ == "__main__":
    main()
