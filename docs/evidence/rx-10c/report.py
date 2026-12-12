"""Check and display the four-reply wait paths. Each row covers 16 calls."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys


HERE = Path(__file__).resolve().parent
SITES = ("server_call", "client_start", "client_body")
SERVER = ("queue", "yield_filled", "yield_empty", "capacity", "reclaim")
BODY = ("data", "trailers")
CASES = [
    (width, gap, depth, pressure, client, relay)
    for width in (1, 4)
    for gap, depth, pressure in [(0, 8, False), (0, 1, False), (10, 8, False), (0, 8, True)]
    for client in ("native", "tonic") if not pressure or client == "native"
    for relay in (False, True)
]


def count(n):
    if type(n) is not int or n < 0:
        raise ValueError(f"invalid count {n!r}")
    return n


def check_site(row, name):
    site = row[name]
    trace = site["trace"]
    if not 1 <= count(trace["peak"]) <= row["width"]:
        raise ValueError(f"impossible overlap at {name}")
    allowed = SERVER if name == "server_call" else ()
    if name == "client_body" and row["client"] == "native":
        allowed = BODY
    totals = Counter()
    for path, n in trace["paths"].items():
        if not count(n) or not path.strip():
            raise ValueError("empty path or group")
        if path == "ready":
            continue
        for reason in path.split():
            if reason not in (*allowed, "other", "multiple"):
                raise ValueError(f"unexpected {name} wait {reason}")
            totals[reason] += n
    if sum(trace["paths"].values()) != 16 or sum(totals.values()) != count(site["pending"]):
        raise ValueError(f"incomplete calls or waits at {name}")
    if row["relay"]:
        count(site["callbacks"])
    elif site["callbacks"] is not None:
        raise ValueError("callbacks recorded in a control")
    return totals


def report(record):
    metadata = {"bytes": 1024, "replies": 4, "calls": 16, "seed": 7, "warmup": 8}
    if {k: v for k, v in record.items() if k != "rows"} != metadata:
        raise ValueError("unexpected four-reply workload")
    rows = record["rows"]
    if len(rows) != len(CASES):
        raise ValueError("missing or extra cells")
    baseline = json.loads((HERE.parent / "rx-10b/results.json").read_text())["rows"]
    lines = []
    differences = []
    for i, (row, expected) in enumerate(zip(rows, CASES)):
        fields = ("width", "gap_ms", "depth", "pressure", "client", "relay")
        if tuple(row[k] for k in fields) != expected:
            raise ValueError(f"wrong cell {i}")
        width, gap, depth, pressure, client, relay = expected
        server, start, body = (check_site(row, site) for site in SITES)
        peak = row["server_call"]["trace"]["peak"]
        if width > 1 and peak == 1:
            raise ValueError("no concurrent service calls")
        if pressure and not server["capacity"]:
            raise ValueError("capacity control did not stall")
        if width == 1 and not pressure:
            for name in SITES:
                if any(row[name][k] != baseline[i][name][k] for k in ("pending", "callbacks")):
                    differences.append(f"{i}/{name}")
        case = "window" if pressure else ("paced" if gap else f"burst{depth}")
        wakes = row["server_call"]["callbacks"] if relay else "-"
        waits = " ".join(f"{server[k]:>4}" for k in (*SERVER, "other", "multiple"))
        body_data = body["data"] if client == "native" else "-"
        lines.append(f"{width} {client:<6} {case:<6} {peak:>4} {wakes:>4} {waits} "
                     f"{sum(start.values()):>5} {sum(body.values()):>4} {body_data:>4}")
    print("Totals per 16 calls. Each original-waker row precedes its relay.")
    print("N client case   peak wake    Q  Y+   Y0  cap  rec  unk  mix start body data")
    print("\n".join(lines))
    print("Serial site differences vs RX-10b", differences)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stdin", action="store_true", help="read a fresh Cargo test")
    if parser.parse_args().stdin:
        captures = [line.split(" ", 1)[1] for line in sys.stdin if line.startswith("FOUR_REPLY_WAITS ")]
        if len(captures) != 1:
            sys.exit("expected one successful FOUR_REPLY_WAITS capture")
        report(json.loads(captures[0]))
    else:
        report(json.loads((HERE / "results.json").read_text()))
