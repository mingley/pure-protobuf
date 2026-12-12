"""Display RX-10b wakes per RPC from a saved report or a fresh Cargo test."""

import argparse
from itertools import product
import json
from pathlib import Path
import sys


CASES = list(product([(0, 8), (0, 1), (10, 8)], ["native", "tonic"]))
SITES = ("server_call", "client_start", "client_body")


def check_counts(row, site, relay, paced):
    pending = row[site]["pending"]
    callbacks = row[site]["callbacks"]
    for value in ([pending, callbacks] if relay else [pending]):
        if type(value) is not int or value < 0 or (paced and value == 0):
            raise ValueError(f"invalid or missing counts at {site}")
    if not relay and callbacks is not None:
        raise ValueError(f"control has a callback count at {site}")
    return pending, callbacks


def report(record):
    rows = record["rows"]
    expected = {"warmup": 8, "calls": 16, "replies": 4, "bytes": 1024, "seed": 7}
    if {k: v for k, v in record.items() if k != "rows"} != expected:
        raise ValueError("unexpected four-reply workload")
    if len(rows) != 2 * len(CASES):
        raise ValueError("expected one control and one relay per case")
    lines = []
    for i, ((gap, depth), client) in enumerate(CASES):
        control, observed = rows[2 * i:2 * i + 2]
        for row, relay in [(control, False), (observed, True)]:
            case = row["gap_ms"], row["depth"], row["client"]
            if row["relay"] is not relay or case != (gap, depth, client):
                raise ValueError(f"unexpected cell {case}, relay {row['relay']}")
        values = []
        for site in SITES:
            original, _ = check_counts(control, site, False, gap > 0)
            pending, callbacks = check_counts(observed, site, True, gap > 0)
            counts = (callbacks, pending, original)
            values.append("/".join(f"{n / record['calls']:g}" for n in counts))
        columns = "  ".join(f"{v:<15}" for v in values).rstrip()
        lines.append(f"{client:<7} {gap:>4} {depth:>5}  {columns}")
    print("Per RPC, each site shows callbacks / pending polls / control pending polls")
    print("client    ms depth  server_call      client_start     client_body")
    print("\n".join(lines))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stdin", action="store_true", help="read Cargo --nocapture output")
    if parser.parse_args().stdin:
        captures = [line.removeprefix("FOUR_REPLY_WAKES ")
                    for line in sys.stdin if line.startswith("FOUR_REPLY_WAKES ")]
        if len(captures) != 1:
            sys.exit("expected exactly one FOUR_REPLY_WAKES line")
        report(json.loads(captures[0]))
    else:
        report(json.loads(Path(__file__).with_name("results.json").read_text()))
