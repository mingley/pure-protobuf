"""Check all clients and summarize the paired diagnostic runs."""
import argparse
import csv
from itertools import permutations
import json
from math import isfinite
from pathlib import Path
from runpy import run_path
from statistics import median

from run import ARMS, CALLS, CODECS, order


def checked(path, runs):
    placements = set()
    throttled = 0
    data = {}
    if runs:
        verify = run_path("bench/tables.py")["verify_rpc"]
        validate = run_path("scripts/grpc-load-smoke.py")["validate_metrics"]
    with path.open() as stream:
        for index, r in enumerate(csv.DictReader(stream)):
            block, slot = int(r["block"]), int(r["slot"])
            codec = r["codec"]
            arm, n = r["arm"], int(r["client_workers"])
            if (block not in range(16) or slot not in range(8) or codec not in CODECS
                    or order(block, codec)[slot] != (arm, n)):
                raise ValueError(f"unexpected assignment at row {index}")
            masks = (r["server_cpus"], r["client_cpus"])
            sides = [set(map(int, m.split(","))) for m in masks]
            if any(len(side) != 2 for side in sides) or sides[0] & sides[1]:
                raise ValueError("need disjoint CPU pairs")
            placements.add(masks[::-1] if block % 2 else masks)
            expected = dict(client="native" if arm == "repeat" else arm, server="tonic",
                            client_codec="prost" if arm == "tonic" else codec, server_codec="prost",
                            workers=2, warmup_rpcs=64, calls=CALLS, shape="client_stream",
                            stream_messages=8, payload_bytes=1024, in_flight=8, connections=1,
                            compression="identity", tls=False, noise=False, first_response=False,
                            direct_replies=False, repeat=block * 16 + CODECS.index(codec) * 8 + slot)
            for k, v in expected.items():
                if r[k] != str(v):
                    raise ValueError(f"{k} mismatch at row {index}")
            key = codec, arm, n, block
            if key in data:
                raise ValueError(f"duplicate sample {key}")
            for k in ("rpc_s", "client_cpu_s", "server_cpu_s", "p50_ns", "p99_ns"):
                if not isfinite(float(r[k])) or float(r[k]) <= 0:
                    raise ValueError(f"invalid {k} at row {index}")
            usage = ("user_us", "system_us", "voluntary", "involuntary")
            if (any(int(r[k]) < 0 for k in (*usage, "throttled"))
                    or int(r["p50_ns"]) > int(r["p99_ns"])):
                raise ValueError(f"invalid counters at row {index}")
            if runs:
                verify(validate, path, r, CALLS)
                label = "-".join(r[k] for k in ("repeat", "shape", "stream_messages", "client", "server"))
                raw = json.loads((path.parent / label / str(CALLS) / "run.json").read_text())
                if raw["client_rusage"] != {k: int(r[k]) for k in usage}:
                    raise ValueError(f"child counters differ in {label}")
            throttled += int(r["throttled"]) > 0
            data[key] = r
    if len(data) != 256 or len(placements) != 1:
        raise ValueError("incomplete or mixed captures")
    for codec in CODECS:
        for placement in (0, 1):
            orders = [order(b, codec) for b in range(placement, 16, 2)]
            if any(set(col) != set(ARMS) for col in zip(*orders, strict=True)):
                raise ValueError("position imbalance")
            adjacent = {pair for row in orders for pair in zip(row, row[1:])}
            if adjacent != set(permutations(ARMS, 2)):
                raise ValueError("predecessor imbalance")
    return data, throttled


def report(path, runs=False):
    data, throttled = checked(path, runs)
    print("# Eight uploads with a fixed Tonic server\n")
    print(f"Sixteen blocks per codec. The cgroup reported throttling during {throttled} of 256 runs. "
          "No samples were removed. [Method](README.md) · [All runs](samples.csv)")
    for codec in CODECS:
        print(f"\n## {codec}\n")
        print("Median rates and process CPU per measured call. Client switch counts are voluntary, "
              "per call. Latencies are in µs. Tonic uses Prost throughout. Repeat is the same native binary.\n")
        print("| Client | Workers | RPC/s | Client µs | Server µs | Switches | p50 | p99 |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")

        def values(arm, field):
            return [float(data[codec, *arm, b][field]) for b in range(16)]

        for arm in ARMS:
            rate, cpu, other, switches, p50, p99 = (median(values(arm, k)) for k in
                ("rpc_s", "client_cpu_s", "server_cpu_s", "voluntary", "p50_ns", "p99_ns"))
            print(f"| {arm[0]} | {arm[1]} | {rate:,.0f} | {cpu * 1e6 / CALLS:.2f} | "
                  f"{other * 1e6 / CALLS:.2f} | {switches / CALLS:.3f} | {p50 / 1000:.1f} | {p99 / 1000:.1f} |")
        print("\nPaired medians and wins. Rates use the first client divided by the second. "
              "Costs use the reverse, so above one always favors the first.\n")
        print("| Comparison | RPC/s | Client CPU | Server CPU | Call p99 |")
        print("| --- | ---: | ---: | ---: | ---: |")
        pairs = [(f"{a} vs {peer}, {n} workers", (a, n), (peer, n))
                 for n in (1, 2) for a, peer in (("native", "before"), ("repeat", "before"),
                 ("native", "repeat"), ("native", "tonic"), ("before", "tonic"))]
        pairs += [(f"{arm}, one vs two", (arm, 1), (arm, 2))
                  for arm in ("native", "repeat", "before", "tonic")]
        for label, a, b in pairs:
            cells = [label.replace("1 workers", "1 worker")]
            for k in ("rpc_s", "client_cpu_s", "server_cpu_s", "p99_ns"):
                x, y = (a, b) if k == "rpc_s" else (b, a)
                ratios = [p / q for p, q in zip(values(x, k), values(y, k), strict=True)]
                cells.append(f"{median(ratios):.3f}× ({sum(q > 1 for q in ratios)}/16)")
            print("| " + " | ".join(cells) + " |")
        gaps = []
        for n in (1, 2):
            rates = [values((arm, n), "rpc_s") for arm in ("native", "repeat")]
            gaps.append(median(abs(x / y - 1) for x, y in zip(*rates, strict=True)))
        print(f"\nMedian absolute rate difference (native divided by repeat, relative to one) "
              f"was {gaps[0]:.1%} with one worker and {gaps[1]:.1%} with two.")

        print("\nOne worker divided by two, paired RPC rates by placement. Eight blocks each.\n")
        print("| Client CPUs | Before | Native | Repeat | Tonic |")
        print("| --- | ---: | ---: | ---: | ---: |")
        for placement in (0, 1):
            cells = [data[codec, "native", 1, placement]["client_cpus"]]
            for arm in ("before", "native", "repeat", "tonic"):
                one, two = (values((arm, n), "rpc_s") for n in (1, 2))
                ratio = median(one[i] / two[i] for i in range(placement, 16, 2))
                cells.append(f"{ratio:.3f}×")
            print("| " + " | ".join(cells) + " |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    parser.add_argument("--check-runs", action="store_true")
    args = parser.parse_args()
    report(args.csv, args.check_runs)
