"""Check every paired cell before reporting timing, process CPU or traced arrivals."""

import argparse
import gzip
import json
import math
from pathlib import Path

from sweep import HERE, PHASES, digest, pins, schedule
from report import check, verify as verify_trace

PINS = {
    "stock": "5649381bf302eb5f8b3a7e68df15b6bb9b5ba154b60ce3d94c04461da4ee3449",
    "thread": "a447c8087dcd9c1f7e7919052002de447220a41534ab7c941d1d9efa68980bc1",
    "driver": "54ca6f0383bacb40947710f79f6f9c1b2c872597a60b91402aa9e1d196436b62",
    "wire_cpu.so": "7ba51d281003cae59db2c463a6fedb4f1769f65929ee35d1d35c3334961b8f36",
    "patch": "19e35e84f868b5969acd1f9b16ccf99220e5aec9f798133650f98fd44a1829c5",
}


def read(directory):
    return {phase: json.loads(gzip.decompress((directory / f"{phase}.json.gz").read_bytes()))
            for phase in PHASES}


def active(row, ok):
    check(row["sockets"] == 1 and row["terminal"] == 32 + ok, "wire population")
    marks = row["marks"]
    check(len(marks) >= 2 and [m[0] for m in marks] == list(range(32, 33 + ok, 128)), "CPU checkpoints")
    for a, b in zip(marks, marks[1:]):
        check(a[4:] == b[4:] == [0, 0] and all(b[i] > a[i] for i in (1, 2, 3)), "CPU clocks or allocator")
    n, wall, client, server = (marks[-1][i] - marks[0][i] for i in range(4))
    return [n, round(client/n/1000, 2), round(server/n/1000, 2),
            round(100*client/wall, 1), round(100*server/wall, 1)]


def cell(row, job):
    check(row["job"] == job, "wrong schedule slot or arguments")
    phase, arm = job["phase"], job["arm"]
    m, peer = row["metrics"], row["ready"]
    check(m.get("pacing") == ("thread" if arm == "thread" else None), "wrong pacer")
    check(row["hook"] == ("wire_cpu.so" if phase == "cpu" else ""), "instrumentation")
    check(("offer_trace" in m) == (phase == "trace") and
          ("marks" in row) == (phase == "cpu"), "mixed phases")
    check(peer["transport"] == "tonic" and peer["response_channel_depth"] == "8" and
          peer["compression"] == "identity" and int(peer.get("reply_gap_ms", 0)) == job["gap_ms"],
          "server settings")
    for key, value in dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
                           payload_request_bytes=1024, payload_response_bytes=1024).items():
        check(m[key] == value and peer[key] == str(value), "payload")
    ok, dropped = m["successful_rpcs"], m["queue_overflows"]
    check(m["warmup_successful_rpcs"] == 32 and m["offered_rpcs"] == job["count"] == ok + dropped and
          m["unstarted_rpcs"] == dropped >= 0, "missing offers")
    check(m["attempted_rpcs"] == m["dispatched_rpcs"] == m["completed_rpcs"] ==
          m["first_response_samples"] == ok > 0, "incomplete workload")
    check(m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0 and
          m["status_errors"] == ({"QUEUE_OVERFLOW": dropped} if dropped else {}) and
          row["exit"] == int(dropped > 0), "RPC outcome")
    elapsed = m["duration_nanos"]
    check(elapsed > 0 and math.isclose(m["throughput_qps"], ok * 1e9 / elapsed), "elapsed")
    lag, first, end = (m[k] for k in ("scheduling_lag_nanos", "first_response_latency_nanos", "e2e_latency_nanos"))
    check(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= elapsed, "scheduling lag")
    for hist in (first, end):
        check(hist["histogram"]["total_count"] == ok and
              0 <= hist["p50_nanos"] <= hist["p99_nanos"] <= hist["max_nanos"] <= elapsed,
              "latency population or clock")
    check(all(first[q] <= end[q] for q in ("p50_nanos", "p99_nanos", "max_nanos")), "first reply")
    prefix = [job[k] for k in ("block", "role", "rate", "gap_ms", "arm")] + [ok, dropped, row["throttles"]]
    if phase == "trace":
        return prefix + list(verify_trace(row, job)[6:12])
    if phase == "cpu":
        return prefix + active(row, ok)
    times = [lag["p50"], lag["p99"]] + [hist[q] for hist in (first, end) for q in ("p50_nanos", "p99_nanos")]
    return prefix + [round(m["throughput_qps"]), *(round(t/1000, 2) for t in times),
                     round(100*lag["p50"]/end["p50_nanos"], 1)]


def replay(data, expected=PINS):
    check(digest(HERE / "candidate.patch") == expected["patch"], "candidate patch changed")
    check(digest(HERE / "sweep.py") == expected["driver"], "capture driver changed")
    result = {}
    for phase in PHASES:
        doc = data[phase]
        check(doc["phase"] == phase and doc["pins"] == expected, "different phase or build")
        check({1, 4} <= set(doc["allowed"]) and doc["quota"] == data["timing"]["quota"] and
              doc["allowed"] == data["timing"]["allowed"], "CPU budget")
        jobs = list(schedule(phase))
        check(len(doc["cells"]) == len(jobs), "incomplete schedule")
        result[phase] = [cell(row, job) for row, job in zip(doc["cells"], jobs)]
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--results", type=Path, default=HERE)
    p.add_argument("--bin-dir", type=Path, help="pin locally rebuilt binaries and CPU hook")
    args = p.parse_args()
    rows = replay(read(args.results), pins(args.bin_dir) if args.bin_dir else PINS)
    labels = dict(timing="ok/s lag_p50_us p99 first_p50_us p99 end_p50_us p99 lag_p50_pct_of_end_p50",
                  cpu="covered client_us server_us client_pct server_pct",
                  trace="pending_0 pending_1_31 pending_32 interval_p50_ns p99 max_offer_lag_ns")
    for phase, cells in rows.items():
        print(phase)
        print("block client rate gap_ms pacer ok rejected throttles", labels[phase])
        for values in cells:
            print(*values)


if __name__ == "__main__":
    main()
