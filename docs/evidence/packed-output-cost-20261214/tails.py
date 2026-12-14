"""Record and validate 10,240 exact wall-clock samples per operation and executable."""
import argparse
import os
import random
from pathlib import Path

from stages import HERE, collect
import report

BLOCKS, SAMPLES = 10, 1024


def record(cpu):
    os.sched_setaffinity(0, {cpu})
    hashes = {link: collect.hashes_at(link + "/") for link in report.BUILDS}
    rows = {f"{link}/{key}": [] for key in sorted(report.KEYS) for link in report.BUILDS}
    timer = []
    before = collect.throttled()
    for block in range(BLOCKS):
        order = list(rows)
        random.Random(6084 + block // 2).shuffle(order)
        for label in order[::1 if block % 2 == 0 else -1]:
            link, key = label.split("/", 1)
            command = [link + "/field.time", *collect.args(key), str(SAMPLES), "tails"]
            rows[label].extend(map(int, collect.output(command).split()))
        clock = collect.output(["./field.time", "clock", "rpc", "read", "0", str(SAMPLES), "tails"])
        timer.extend(map(int, clock.split()))
    events = None if before is None else collect.throttled() - before
    collect.save("tails", cpu=cpu, sha256=hashes, rows=rows, timer=timer, throttled=events)


def percentiles(times):
    report.validate_samples(times, BLOCKS * SAMPLES)
    return "/".join(str(report.percentile(times, p)) for p in (50, 99))


def show(folder):
    hashes, _ = report.work(folder)
    saved = report.load(folder / "tails.json.gz")
    expected = {f"{link}/{key}" for key in report.KEYS for link in report.BUILDS}
    if saved["sha256"] != hashes or saved["rows"].keys() != expected:
        raise ValueError("mixed builds or missing operations")
    print(f"CPU {saved['cpu']}, {BLOCKS * SAMPLES} samples per cell, throttle events {saved['throttled']}")
    print("p50/p99 ns including timer. Empty operation:", percentiles(saved["timer"]))
    print("case                      pbrs A     pbrs B     Prost A    Prost B")
    for case in report.CASES:
        cells = [percentiles(saved["rows"][f"{link}/{case}/{peer}/rpc"])
                 for peer in report.PEERS for link in report.BUILDS]
        print(f"{case:25}", *(f"{cell:10}" for cell in cells))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--collect", type=int, metavar="CPU")
    parser.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    if args.collect is not None:
        record(args.collect)
    else:
        show(args.results)
