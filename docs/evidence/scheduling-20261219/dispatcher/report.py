"""Validate the complete schedule, including offers missing from the tail."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median

from run import ARMS, PEERS, RATES, SECONDS, due, schedule


def sample(row, rate, peer):
    metrics = row["metrics"]
    ready = peer == "ready"
    unit = "tasks" if ready else "rpcs"
    counts = {k: metrics[f"{k}_{unit}"] for k in
              ("offered", "dispatched", "completed", "unfinished", "failed")}
    assert all(isinstance(x, int) and x >= 0 for x in counts.values())
    rejected = metrics["rejected_tasks" if ready else "queue_overflows"]
    missing = due(rate) - counts["offered"]
    assert counts["offered"] == counts["dispatched"] + rejected
    assert counts["dispatched"] == counts["completed"] + counts["unfinished"]
    assert 0 <= counts["failed"] <= counts["completed"]
    assert 0 <= rejected and 0 <= missing
    assert metrics.get("first_unoffered_ns") == (
        counts["offered"] * round(1e9 / rate) if missing else None)
    complete = not (rejected or missing or counts["unfinished"] or counts["failed"])
    assert row["status"] == int(not complete)
    lag = metrics["scheduling_lag_nanos"]
    assert 0 <= lag["p50"] <= lag["p99"] <= lag["max"]
    p50 = first = end = None
    if ready:
        assert (metrics["kind"], metrics["distribution"], metrics["max_in_flight"]) == (
            "generator_control", "constant", 512)
        assert (metrics["rate"], metrics["requested_tasks"], metrics["window_secs"]) == (
            rate, due(rate), SECONDS)
    else:
        assert metrics["duration_nanos"] >= SECONDS * 10**9
        assert metrics["unstarted_rpcs"] == rejected
        assert metrics["attempted_rpcs"] == counts["dispatched"]
        assert metrics["status_errors"].get("QUEUE_OVERFLOW", 0) == rejected
        assert sum(metrics["status_errors"].values()) == rejected + counts["failed"]
        assert metrics["successful_rpcs"] + counts["failed"] == counts["completed"]
        assert metrics["timeouts"] <= counts["failed"]
        assert metrics["warmup_successful_rpcs"] == 3
        assert (metrics["payload_request_bytes"], metrics["payload_response_bytes"]) == (0, 64)
        assert metrics["first_response_samples"] == metrics["first_response_latency_nanos"]["count"]
        if complete:
            assert metrics["e2e_latency_nanos"]["count"] == metrics["first_response_samples"] == due(rate)
            p50 = metrics["e2e_latency_nanos"]["p50_nanos"]
            first = metrics["first_response_latency_nanos"]["p99_nanos"]
            end = metrics["e2e_latency_nanos"]["p99_nanos"]
    dispatch = metrics.get("dispatch")
    assert bool(dispatch) == (row["arm"] == "pinned")
    if dispatch:
        assert (dispatch["worker_cpu"], dispatch["cpu"]) == tuple(map(int, row["client_cpus"].split(",")))
        assert dispatch["first_polls"] == counts["dispatched"]
        assert 0 <= dispatch["pending_handoffs"] <= dispatch["first_polls"]
        if ready:
            assert dispatch["pending_handoffs"] == 0
        assert 0 <= dispatch["max_before_admission_ns"] <= lag["max"]
        assert 0 <= dispatch["late_by_period"] <= counts["offered"]
    assert min(row[k] for k in ("user", "system", "throttles", "involuntary")) >= 0
    return dict(**counts, rejected=rejected, missing=missing, complete=int(complete),
                cpu_ms=(row["user"] + row["system"]) * 1000,
                lag50=lag["p50"], lag99=lag["p99"], peak=lag["max"],
                end50=p50, first99=first, end99=end, status=row["status"],
                late=dispatch["late_by_period"] if dispatch else None,
                throttle=row["throttles"], involuntary=row["involuntary"])


def check(records):
    data = {}
    placements = set()
    hashes = set()
    for record, (block, rate, peer, order) in zip(records, schedule(), strict=True):
        assert (record["block"], record["rate"], record["peer"]) == (block, rate, peer)
        builds = record["builds"]
        hashes.add((builds["before"], builds["trial"]))
        for pos, (r, arm) in enumerate(zip(record["rows"], order, strict=True)):
            assert r["arm"] == arm
            masks = record["server_cpus"], r["client_cpus"]
            assert len({int(x) for side in masks for x in side.split(",")}) == 4
            placements.add(masks[::-1] if block % 2 else masks)
            key = block, rate, peer, arm
            assert key not in data
            data[key] = dict(block=block, rate=rate, peer=peer, arm=arm, order=pos,
                             cpus=r["client_cpus"], **sample(r, rate, peer))
    assert len(hashes) == len(placements) == 1
    assert len(set(next(iter(hashes)))) == 2
    for (block, rate, peer, arm), row in data.items():
        if peer == "ready":
            row.update(lag_ok=None, both_ok=None)
            continue
        ready = data[block, rate, "ready", arm]
        valid = row["complete"] and 10 * row["peak"] <= row["end50"]
        both = valid and ready["complete"] and 10 * ready["peak"] <= row["end50"]
        row.update(lag_ok=int(valid), both_ok=int(both))
    return data


def report(data):
    print("# Constant arrivals with a pinned dispatcher\n")
    print("[Method](README.md) · [Every run](runs.csv) · [Raw summaries](reports.jsonl.gz)\n")
    print("Six blocks per row. All time columns are ms. CPU includes the dispatcher. "
          "CPU and lag percentiles are medians. Peak is the worst single lag. "
          "Counts are totals. Ready runs schedule tasks without an RPC.\n")
    for rate in RATES:
        print(f"## {rate:,} offers/s\n")
        print("| Client | Driver | Offered | Dispatched | Rejected | Missing | Completed | Complete runs | "
              "CPU | Lag p50 | Lag p99 | Peak | Pass | Both pass |")
        print("| --- | --- |" + " ---: |" * 12)
        for peer in PEERS:
            for arm in ARMS:
                rows = [data[b, rate, peer, arm] for b in range(6)]

                def total(name):
                    return sum(r[name] for r in rows)

                def mid(name):
                    return median(r[name] for r in rows)

                passed = "– | –" if peer == "ready" else f"{total('lag_ok')}/6 | {total('both_ok')}/6"
                print(f"| {peer} | {arm} | {total('offered'):,} | {total('dispatched'):,} | "
                      f"{total('rejected'):,} | "
                      f"{total('missing'):,} | {total('completed'):,} | {total('complete')}/6 | "
                      f"{mid('cpu_ms'):.1f} | {mid('lag50')/1e6:.4f} | {mid('lag99')/1e6:.4f} | "
                      f"{max(r['peak'] for r in rows)/1e6:.3f} | {passed} |")
        print()
    print("Pass requires every call and peak lag at most 10% of median completion latency. "
          "Both pass applies the same limit to the matching ready control. "
          "The CSV retains the latency diagnostics on complete runs, including failures of the lag check.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    if args.input.is_dir():
        files = [args.input / f"{b}-{rate}-{peer}.json.gz" for b, rate, peer, _ in schedule()]
        assert set(args.input.glob("*.json.gz")) == set(files)
        raw = b"".join(gzip.decompress(p.read_bytes()) + b"\n" for p in files)
    else:
        raw = gzip.decompress(args.input.read_bytes())
    records = [json.loads(line) for line in raw.splitlines()]
    data = check(records)
    source = args.input if args.input.is_dir() else args.input.parent
    builds = (source / "builds.json").read_bytes()
    assert records[0]["builds"] == json.loads(builds)
    args.out.mkdir(exist_ok=True)
    if args.input.is_dir():
        (args.out / "builds.json").write_bytes(builds)
        (args.out / "reports.jsonl.gz").write_bytes(gzip.compress(raw, mtime=0))
    with (args.out / "runs.csv").open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=next(iter(data.values())), lineterminator="\n")
        writer.writeheader()
        writer.writerows(data.values())
    report(data)


if __name__ == "__main__":
    main()
