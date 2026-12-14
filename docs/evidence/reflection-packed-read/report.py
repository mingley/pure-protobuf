"""Check and summarize one archived dev-loop capture. Pair order matters."""
import gzip
import json
from pathlib import Path
from statistics import median
import sys

CASES = "empty one short ids split hybrid unpacked mixed wide words double sint bool expanded scalar several nested".split()
SIDES = ("pbrs", "reflect")


def orders():
    for _ in range(2):
        for cases in (CASES, CASES[::-1]):
            for sides in (SIDES, SIDES[::-1]):
                yield sides, cases


def report(folder):
    data = json.loads(gzip.decompress((folder / "data.json.gz").read_bytes()))
    cost, pairs = data["cost"], data["timing"]
    for (sides, cases), pair in zip(orders(), pairs, strict=True):
        assert tuple(pair) == sides
        for side in sides:
            assert list(pair[side]) == cases and list(cost[side]) == CASES
            for key, (size, n, cpu, wall, p50, p99) in pair[side].items():
                row = cost[side][key]
                assert size == row["bytes"] == cost["pbrs"][key]["bytes"]
                assert n == min(80000, max(1500, 2_000_000 // (size + 16)))
                assert cpu > 0 and wall > 0 and 0 < p50 <= p99
                assert row["requested"] >= row["requests"] >= 0 and sum(row["ir_256"].values()) > 0

    print(data["source"], *data["versions"], data["sizes"])
    print(data["cpu"], data["affinity"], data["quota"], "throttled µs",
          data["after"]["throttled_usec"] - data["before"]["throttled_usec"])
    print("pbrs / prost-reflect      CPU ns     wall ns      p50 ns      p99 ns         Ir  requests   requested B    paired CPU ratio [range]")
    for key in CASES:
        def both(values):
            return "/".join(str(round(v)) for v in values)
        def time(side, col):
            rows = [pair[side][key] for pair in pairs]
            return median(row[col] / (row[1] if col < 4 else 1) for row in rows)
        clocks = [both(time(side, col) for side in SIDES) for col in range(2, 6)]
        ir = both(sum(cost[s][key]["ir_256"].values()) / 256 for s in SIDES)
        req, size = (both(cost[s][key][k] for s in SIDES) for k in ("requests", "requested"))
        ratios = [p["reflect"][key][2] / p["pbrs"][key][2] for p in pairs]
        print(f"{key:10} {cost['pbrs'][key]['bytes']:4}", *(f"{c:>11}" for c in clocks),
              f"{ir:>11} {req:>8} {size:>13} {median(ratios):7.3f} [{min(ratios):.3f}, {max(ratios):.3f}]")
    for side in SIDES:
        print(f"IDs, {side} self instructions per message")
        counts = cost[side]["ids"]["ir_256"]
        for symbol, value in sorted(counts.items(), key=lambda item: -item[1])[:7]:
            print(f"{value / 256:8.0f} {value / sum(counts.values()):6.1%} {symbol[:100]}")


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
