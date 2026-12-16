"""Replay both server intervals in their original blocks, keeping both repeats."""
import gzip
import json
from pathlib import Path
from statistics import median
import cadence as c

SHA = "d98b4444cdac6c8974c574fb663ac38b9efec1160635983fd4428812758b9302"


def captures(root, digest):
    previous = 0
    for name in ("fixed1", "closed1", "closed2", "fixed2"):
        path = root / f"{name}.gz"
        closed = name.startswith("closed")
        cells, throttles, micros = c.load(path, digest, closed, previous)
        # A rerun must come from another launch sequence, not a copied file.
        with gzip.open(path, "rt") as log:
            previous = json.loads(log.readlines()[-2])["clocks_ns"][-1]
        yield name, cells, throttles, micros


def report(root):
    logs = {name: (cells, count, micros) for name, cells, count, micros in captures(root, SHA)}
    print("# Fixed-rate admission\n")
    print("Four blocks per launch condition. Timely means a complete launch with maximum")
    print("scheduling lag ≤ 10% of median completion latency. Each row includes both")
    print("servers and both intervals. The gate also checks CPU throttling and rate drift.\n")
    print("| Run | Slots | Gap (ms) | Scheduled | Offered | OK | Queue full | Timely / launches | Gate |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |")
    for name in ("fixed1", "fixed2"):
        cells, count, micros = logs[name]
        for (slots, gap), arms in sorted(cells.items()):
            rows = [row for values in arms.values() for row in values]
            totals = " | ".join(f"{sum(r[k] for r in rows):,}" for k in c.TOTALS[:4])
            timely = sum(r.get("within_max", False) for r in rows)
            gate = "Pass" if c.eligible(arms, count, micros) else "Hold"
            print(f"| {name} | {slots} | {gap} | {totals} | {timely}/{len(rows)} | {gate} |")
    print("\n## Closed loop at achieved rates\n")
    print("Each value is the median of four launches. Latencies are launch p99s in µs,")
    print("CPU is process µs per completion. Arrows go from interval 61 to 16.")
    print("The rate ratio uses the median of the four paired ratios, 16 divided by 61.")
    print("The last column counts pairs where 16 improved both tails and rate.\n")
    print("| Run | Slots | Gap (ms) | Server | Calls per interval | RPC/s | Rate ratio | First | Final | Client CPU | Server CPU | All three |")
    print("| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name in ("closed1", "closed2"):
        cells, count, micros = logs[name]
        c.require(not (count or micros), "throttling in closed-loop archive")
        for (slots, gap), arms in sorted(cells.items()):
            for peer in ("native", "tonic"):
                before, after = (arms[peer, n] for n in (61, 16))
                pairs = list(zip(before, after, strict=True))
                ratio = median(y["qps"]/x["qps"] for x, y in pairs)
                wins = sum(y["qps"] > x["qps"] and y["first"] < x["first"] and y["done"] < x["done"]
                           for x, y in pairs)
                total = sum(r["ok"] for r in before)
                def change(key):
                    return " → ".join(f"{median(r[key] for r in group):,.1f}" for group in (before, after))
                times = " | ".join(change(k) for k in ("first", "done", *c.replay.COSTS))
                print(f"| {name} | {slots} | {gap} | {peer} | {total:,} | {change('qps')} | "
                      f"{ratio:.3f}× | {times} | {wins}/{len(pairs)} |")


if __name__ == "__main__":
    report(Path(__file__).resolve().parent)
