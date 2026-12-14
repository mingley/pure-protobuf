"""Validate the captures and compare the same operation and output ownership."""
import argparse
from pathlib import Path

import report


def span(values):
    return f"{min(values):.3f}–{max(values):.3f}"


def work(values, case, peer):
    rows = [values[f"{link}/{case}/{peer}/rpc"] for link in report.BUILDS]
    if rows[0][1:] != rows[1][1:]:
        raise ValueError(f"allocation changes across links for {case}, {peer}")
    a, b = rows
    return f"{a[0]:g}/{b[0]:g} {a[1]:g}/{a[2]:g}B"


def show(here, groups, modes):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=here)
    parser.add_argument("cases", nargs="*", help="show CPU, elapsed, p50/p99, instructions and allocations")
    args = parser.parse_args()
    hashes, values = report.work(args.results)
    data = report.read_times(args.results, hashes)
    data += report.read_times(args.results / "extra", hashes)
    if len({d["cpu"] for d in data}) != 4:
        raise ValueError("expected four different CPUs")
    print("Same source, two links. Throttle events:", *(d["throttled"] for d in data))
    if args.cases:
        print("Short latency checks use 1,024 samples. Use tails.py for 10,240 per case and link.")
        for case in args.cases:
            if case not in report.CASES:
                parser.error("choose a case printed by stages.py without arguments")
            report.detail(data, values, case)
        return

    captures = [(d["rows"], clock) for d in data for clock in (1, 2)]
    print("Ir per link and calls/bytes per operation. CPU and elapsed are Prost/pbrs. A/B spans both clocks.")
    print("case                     pbrs work         Prost work        CPU         elapsed     A/B pbrs    A/B Prost")
    for prefix, n in groups:
        for mode in modes:
            case = f"{prefix}{mode}{n}"
            speed = [span([report.versus_prost(d["rows"], case, "rpc", link, clock)
                           for d in data for link in report.BUILDS]) for clock in (1, 2)]
            links = [span([report.ratio(rows, f"old/{case}/{peer}/rpc", f"new/{case}/{peer}/rpc", clock)
                           for rows, clock in captures]) for peer in report.PEERS]
            print(f"{case:24} {work(values, case, 'pbrs'):17} {work(values, case, 'prost'):17}",
                  *speed, *links)

    print("Same link with one header / without it")
    for prefix, n in groups:
        if not prefix.endswith("full"):
            continue
        for mode in modes:
            full = f"{prefix}{mode}{n}"
            empty = f"{prefix}nomap{mode}{n}"
            for peer in report.PEERS:
                ratios = [report.ratio(rows, f"{link}/{full}/{peer}/rpc",
                                       f"{link}/{empty}/{peer}/rpc", clock)
                          for rows, clock in captures for link in report.BUILDS]
                print(f"{full:24} {peer:5} {span(ratios)}")
