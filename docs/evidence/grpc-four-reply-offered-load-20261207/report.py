"""Verify every population and print independent latency and active CPU measurements."""

import argparse
import gzip
import json
from pathlib import Path

from screen import BURST_RATES, ROLES, schedule, warmup_calls

ROOT = Path(__file__).resolve().parent


def rows(name, results):
    report = json.loads(gzip.decompress((results / f"{name}.json.gz").read_bytes()))
    assert report["server_sha256"] == "358c388389cc33c699ae4cb6b34039b1e17f580c9f7d6107dd97c7ffe1462a44"
    assert report["client_sha256"] == "482c0d5b73441f492f48f4beb2af59de90216a0b03315eccb9a2d61d0ac93d0e"
    cells = report["cells"]
    jobs = schedule(name)
    if len(cells) != len(jobs):
        raise ValueError(f"{name} schedule requires {len(jobs)} cells, found {len(cells)}")
    for index, (r, expected) in enumerate(zip(cells, jobs), start=1):
        actual = tuple(r[k] for k in ("role", "block", "rate", "requested", "gap_ms", "mode"))
        if actual != expected:
            raise ValueError(f"{name} cell {index} differs from schedule: expected {expected}, found {actual}")
        m = r["metrics"]
        n = r["requested"]
        assert m["offered_rpcs"] == n
        assert m["successful_rpcs"] + m["failed_rpcs"] + m["timeouts"] + m["queue_overflows"] == n
        assert m["completed_rpcs"] == m["dispatched_rpcs"] == m["successful_rpcs"]
        assert m["queue_overflows"] == m["unstarted_rpcs"] and not m["unfinished_rpcs"]
        assert m["status_errors"] == ({"QUEUE_OVERFLOW": m["queue_overflows"]} if m["queue_overflows"] else {})
        assert m["failed_rpcs"] == m["timeouts"] == 0
        assert m["first_response_samples"] == m["successful_rpcs"]
        assert m["warmup_successful_rpcs"] == r["warm"] == warmup_calls(r["gap_ms"])
        assert m["payload_validation"] == "full-body"
        assert bool(r["client_exit"]) == bool(m["queue_overflows"])
        if name != "timing":
            assert r["selected_sockets"] == 1 and r["trailing_headers"] == r["warm"] + m["successful_rpcs"]
            marks = r["marks"]
            assert marks[0][0] == r["warm"]
            assert 0 <= r["trailing_headers"] - marks[-1][0] < 128
            assert all(b[0] > a[0] and b[1] > a[1] and b[2] >= a[2] and b[3] >= a[3]
                       for a,b in zip(marks, marks[1:]))
        yield r


def latency(m, key, quantile):
    return m[key][quantile + "_nanos"] / 1e6


def in_budget(r):
    m = r["metrics"]
    return (m["successful_rpcs"] >= 0.99 * r["requested"] and
            m["failed_rpcs"] == m["timeouts"] == 0 and latency(m, "e2e_latency_nanos", "p99") <= 5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=ROOT, help="directory containing the three captures")
    args = parser.parse_args()
    captures = {phase: list(rows(phase, args.results)) for phase in ("timing", "cpu", "alloc")}
    timed = captures["timing"]
    print("block role gap offered/s success/offers rejected achieved/s first p50/p99 ms complete p50/p99 ms budget")
    for r in timed:
        m=r["metrics"]
        qt = [latency(m,key,q) for key in ("first_response_latency_nanos","e2e_latency_nanos") for q in ("p50","p99")]
        print(r["block"], r["role"], r["gap_ms"], r["rate"], f'{m["successful_rpcs"]}/{r["requested"]}',
              m["queue_overflows"], round(m["throughput_qps"]), *(round(x,3) for x in qt), in_budget(r))
    for phase in ("cpu", "alloc"):
        print(phase, "block role gap offered/s measured completions client/server CPU us per covered completion, server allocs/bytes")
        for r in captures[phase]:
            start, end = r["marks"][0], r["marks"][-1]
            n=end[0]-start[0]
            print(r["block"],r["role"],r["gap_ms"],r["rate"],n,
                  *(round((end[i]-start[i])/(1000*n),3) for i in (2,3)),
                  *(round((end[i]-start[i])/n,2) for i in (4,5)) if phase=="alloc" else ())
    burst = {(r["block"], r["role"], r["rate"]): in_budget(r) for r in timed if r["gap_ms"] == 0}
    for role in ROLES:
        passed = [rate for rate in BURST_RATES if burst[1, role, rate] and burst[2, role, rate]]
        print(role,"rates passing in both burst blocks:",passed)


if __name__ == "__main__":
    main()
