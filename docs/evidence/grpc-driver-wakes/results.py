"""Check raw driver reports, then print every run or paired changes at equal admission."""
import argparse
import csv
import gzip
from itertools import batched, combinations
import json
from pathlib import Path
import signal
import statistics
import sys

from wakes import ARMS, HERE, binaries, jobs, pacing, sources

BUILDS = {
    "base": "db06dd95749b000cc8659a1bc0838e1c5ecede409ab307b2bf7b162610474a6b",
    "spin": "1fbf52477aebde9ecbbe7d4be9a3f9b6807b2fa01624488e945e433230b0f37f",
    "sleep": "b89aaf06a368135d34235f4731276acaef447edd4c4a4b100735f2e3ecc0670f"
}
check = pacing.check


def usage(before, after):
    keys = {"user_us", "system_us", "voluntary", "involuntary"}
    for snap in (before, after):
        check(snap.keys() == keys and all(type(v) is int and v >= 0 for v in snap.values()),
              "invalid usage snapshot")
    delta = {key: after[key] - before[key] for key in keys}
    cpu = delta["user_us"] + delta["system_us"]
    check(min(delta.values()) >= 0 and cpu > 0, "invalid process delta")
    return dict(cpu_us=cpu, user_us=delta["user_us"], system_us=delta["system_us"],
                voluntary=delta["voluntary"], involuntary=delta["involuntary"])


def replay(data, builds=BUILDS):
    check(data["binaries"] == builds and set(builds) == set(ARMS) and
          len(set(builds.values())) == 3 and data["sources"] == sources(), "build or source mismatch")
    check(data["workers"] == 2 and len(data["cores"]) == 2 and data["cores"][0] != data["cores"][1],
          "worker count or core placement")
    return verify_rows(data["cells"], jobs())


def verify_rows(cells, expected):
    rows, previous = [], None
    for row, job in zip(cells, expected, strict=True):
        check(job == row["job"], "workload or order mismatch")
        check(previous is None or row["before"] == previous, "gap in child accounting")
        client = usage(row["before"], row["client_done"])
        metrics = row["metrics"]
        control = "control" in job
        elapsed = metrics["elapsed_nanos" if control else "duration_nanos"]
        check(elapsed >= (job["count"] - 1) * (10**9 // job["rate"]), "short schedule")
        check(metrics.get("first_unoffered_ns") is None and "offer_trace" not in metrics,
              "partial or traced schedule")
        lag = metrics["scheduling_lag_nanos"]
        check(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= elapsed, "invalid scheduling lag")
        if control:
            success, rejected = pacing.control(metrics, job)
            check(not {"ready", "peer_done", "peer_exit"}.intersection(row), "peer in control")
            previous = row["client_done"]
            peer, label = dict.fromkeys(client), "control"
            p50 = p99 = budget = lag_ok = None
        else:
            success, rejected = pacing.rpc(row, job)
            check(row["peer_exit"] == -signal.SIGTERM, "unexpected peer exit")
            peer = usage(row["client_done"], row["peer_done"])
            previous = row["peer_done"]
            label = job["role"] + "->" + job["peer"]
            end = metrics["e2e_latency_nanos"]
            p50, p99 = end["p50_nanos"], end["p99_nanos"]
            # Necessary screens for this diagnostic. Neither qualifies an endpoint.
            budget = success * 100 >= 99 * job["count"] and p99 <= 5_000_000
            lag_ok = lag["p50"] * 10 <= p50
        check(row["exit"] == int(rejected > 0), "exit disagrees with outcome")
        record = dict(block=job["block"], rate=job["rate"], pair=label,
                      gap_ms=job.get("gap_ms", 0), arm=job["arm"], completed=success,
                      rejected=rejected, successful_per_s=round(success * 1e9 / elapsed, 2),
                      lag50_ns=lag["p50"], lag99_ns=lag["p99"], lag_max_ns=lag["max"],
                      end50_ns=p50, end99_ns=p99,
                      lag50_ok=lag_ok, workload_ok=budget)
        for process, values in (("client", client), ("peer", peer)):
            record.update({process + "_" + k: v for k, v in values.items()})
        rows.append(record)
    return rows


def comparisons(rows):
    # Match within a block, rate and endpoint pair. Never pick a closer run
    # from another block to rescue a difference in admission.
    for group in batched(rows, 3):
        arms = {row["arm"]: row for row in group}
        check(set(arms) == set(ARMS) and len({(r["block"], r["rate"], r["pair"], r["gap_ms"])
                                             for r in group}) == 1, "unpaired rows")
        if group[0]["gap_ms"]:
            continue
        for a, b in combinations(ARMS, 2):
            left, right = arms[a], arms[b]
            if left["completed"] == right["completed"]:
                yield left, right


def summary(rows):
    matches = list(comparisons(rows))
    fields = [p + "_" + metric for p in ("client", "peer")
              for metric in ("cpu_us", "voluntary", "involuntary")]
    print("rate,kind,from,to,matched,total," + ",".join(f"median_{k}_delta_pct" for k in fields))
    for rate in (2000, 8000):
        for control in (True, False):
            for a, b in combinations(ARMS, 2):
                pairs = [(x, y) for x, y in matches if x["rate"] == rate and
                         (x["pair"] == "control") == control and (x["arm"], y["arm"]) == (a, b)]
                deltas = []
                for key in fields:
                    # Avoid reporting a different subset if a reference count is zero.
                    if not pairs or not all(x[key] for x, _ in pairs):
                        deltas.append("")
                        continue
                    changes = [100 * (y[key] / x[key] - 1) for x, y in pairs]
                    deltas.append(round(statistics.median(changes), 2))
                print(rate, "control" if control else "RPC", a, b, len(pairs), 3 if control else 12,
                      *deltas, sep=",")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=HERE / "cells.json.gz")
    parser.add_argument("--bin-dir", type=Path, help="pin fresh results to local builds")
    parser.add_argument("--matched", action="store_true", help="compare CPU and switches at equal admission")
    args = parser.parse_args()
    data = json.loads(gzip.decompress(args.input.read_bytes()))
    rows = replay(data, binaries(args.bin_dir) if args.bin_dir else BUILDS)
    if args.matched:
        summary(rows)
    else:
        writer = csv.DictWriter(sys.stdout, fieldnames=rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)
