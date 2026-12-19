"""Validate and summarize the fixed-server client controls."""
import argparse
import csv
from collections import defaultdict
from math import isfinite
from pathlib import Path
from statistics import median

from repeat import EXTRA, ORDERS, WORK, WORKER_ORDERS


def read(path, workers):
    orders = WORKER_ORDERS if workers else ORDERS
    work = WORK + EXTRA if workers else WORK
    groups = defaultdict(list)
    placement = None
    seen = set()
    throttle = count = 0
    with path.open() as file:
        for row in csv.DictReader(file):
            block, slot = int(row["block"]), int(row["slot"])
            key = (block, slot, row["shape"], int(row["stream_messages"]), int(row["calls"]))
            if (key in seen or key[2:] not in work or not 0 <= block < 2 * len(orders)
                    or not 0 <= slot < 4 or int(row["repeat"]) != 4 * block + slot):
                raise ValueError(f"unexpected sample {key}")
            seen.add(key)
            expected = orders[(block // 2 + 3 * (block % 2)) % len(orders)][slot]
            size = int(row.get("client_workers", 2))
            if size != (1 if expected.islower() else 2):
                raise ValueError("unexpected worker count")
            fixed = dict(client="before" if expected.upper() == "A" else "native",
                         server="before", workers="2", warmup_rpcs="64", compression="identity",
                         payload_bytes="1024", in_flight="8", connections="1", tls="False",
                         noise="False", direct_replies="False", first_response="False",
                         client_codec="prost", server_codec="prost")
            if any(row[k] != v for k, v in fixed.items()):
                raise ValueError("changed experiment settings")
            pair = (row["server_cpus"], row["client_cpus"])
            if block % 2:
                pair = pair[::-1]
            if placement is None:
                placement = pair
            a, b = (list(map(int, group.split(","))) for group in pair)
            if pair != placement or len(a) != 2 or len(b) != 2 or len(set(a + b)) != 4:
                raise ValueError("unbalanced CPU placement")
            stats = {k: int(row[k]) for k in ("user_us", "system_us", "voluntary", "involuntary", "throttled")}
            if min(stats.values()) < 0 or stats["user_us"] == 0 or stats["system_us"] == 0:
                raise ValueError("invalid resource count")
            throttle += stats["throttled"]
            count += key[-1]
            stats["cpu"] = stats["user_us"] + stats["system_us"]
            stats["rpc_s"] = float(row["rpc_s"])
            stats["server"] = float(row["server_cpu_s"])
            stats["p99"] = int(row["p99_ns"])
            if any(not isfinite(v) or v <= 0 for v in (stats["rpc_s"], stats["cpu"], stats["server"])):
                raise ValueError("invalid rate or CPU")
            groups[key[2:], block, expected].append(stats)
    if len(seen) != 8 * len(orders) * len(work):
        raise ValueError("missing samples")
    print(f"{len(seen)} runs · {count:,} successful RPCs · {throttle} throttled periods\n")
    return groups, work, range(2 * len(orders))


def aggregate(series):
    return {k: sum(row[k] for row in series) / len(series) for k in series[0]}


def label(case):
    name, n, _ = case
    return "unary" if name == "unary" else f"{name} × {n}"


def comparison(case, left, right, pairs):
    def change(field):
        if any(not a[field] for a, _ in pairs):
            return "–"
        return f"{100 * (median(b[field] / a[field] for a, b in pairs) - 1):+.1f}%"

    wins = sum(b["rpc_s"] > a["rpc_s"] for a, b in pairs)
    rates = [f"{median(v['rpc_s'] for v in side):,.0f}" for side in zip(*pairs)]
    p99 = change("p99") if case[-1] >= 10_000 else "–"
    values = [change(k) for k in ("rpc_s", "cpu", "user_us", "system_us", "server", "voluntary", "involuntary")]
    fields = [f"{left} → {right}", label(case), *rates, f"{wins}/{len(pairs)}", *values, p99]
    print("|", " | ".join(fields), "|")


def report(path, workers):
    groups, work, blocks = read(path, workers)
    print("| Clients | Work | First RPC/s | Second RPC/s | Wins | Rate | Client CPU | User | System | Server CPU | Voluntary | Involuntary | p99 |")
    print("| --- | --- |" + " ---: |" * 11)
    comparisons = ("Aa", "Bb", "ab", "AB") if workers else ("AB",)
    for left, right in comparisons:
        for case in work:
            pairs = [(aggregate(groups[case, i, left]), aggregate(groups[case, i, right])) for i in blocks]
            comparison(case, left, right, pairs)
    if workers:
        return
    print()
    print("| Same client | Median rate gap | Max rate gap | Median CPU gap | Max CPU gap | More CPU | More voluntary | More involuntary |")
    print("| --- |" + " ---: |" * 7)
    for case in work:
        controls = [sorted(groups[case, i, key], key=lambda v: v["rpc_s"])
                    for key in "AB" for i in blocks]
        fields = []
        for field in ("rpc_s", "cpu"):
            gaps = [max(x[field], y[field]) / min(x[field], y[field]) - 1 for x, y in controls]
            fields.extend(f"{100 * fn(gaps):.1f}%" for fn in (median, max))
        for field in ("cpu", "voluntary", "involuntary"):
            more = sum(x[field] > y[field] for x, y in controls)
            fields.append(f"{more}/{len(controls)}")
        print("|", " | ".join([label(case), *fields]), "|")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    parser.add_argument("--vary-client-workers", action="store_true")
    args = parser.parse_args()
    report(args.csv, args.vary_client_workers)
