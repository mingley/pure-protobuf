"""Pair each RPC measurement with its control in the same execution block."""
import argparse
import csv
from itertools import product
import json
from pathlib import Path
from runpy import run_path
from statistics import median

from pool import ENDPOINTS, ORDER, TREATMENTS, cell_for
from sender import PAIRS

bench = run_path("bench/rpc.py")
tables = run_path("bench/tables.py")
check = tables["check"]
validate = run_path("scripts/grpc-load-smoke.py")["validate_metrics"]
work = [(s, n) for s, sizes in bench["SHAPES"].items() for n in sizes]
blocks = range(8)


def load(args):
    data = {}
    for n in ([args.connections] if args.sender else [1, 4]):
        label = "sender" if n == 1 else "picker"
        path = args.root / (f"{label}.csv" if args.sender else f"pool-{n}.csv")
        with path.open(newline="") as file:
            for row in csv.DictReader(file):
                block, pos = int(row["repeat"]), int(row["position"])
                shape, count = row["shape"], int(row["stream_messages"])
                pair = row["client"], row["server"]
                key = (shape, count), block, pair, n
                check(key not in data, f"duplicate {key}")
                check(block in blocks and (shape, count) in work, f"unknown workload {key}")
                cpus = args.cpus
                if args.sender:
                    check(pos in range(4) and pair == PAIRS[((0, 1, 3, 2)[pos] + block // 2) % 4],
                          f"incorrect sender order {key}")
                    if block % 2:
                        cpus = cpus[::-1]
                else:
                    check(pos in range(8) and (*pair, n) == TREATMENTS[(ORDER[pos] + block) % 8],
                          f"incorrect pool order {key}")
                cell = cell_for(0 if args.sender else block, cpus, shape, count, n)
                cell.update(repeat=block, server_codec="prost", client_codec="prost",
                            calls=bench["volume"](cell))
                check(all(str(v) == row[k] for k, v in cell.items()), f"settings {key}")
                if args.runs:
                    folder = args.runs if args.sender else args.runs / str(n)
                    calls = int(row["calls"])
                    tables["verify_rpc"](validate, folder / "samples.csv", row, calls)
                    label = f"{block}-{shape}-{count}-{pair[0]}-{pair[1]}"
                    report = json.loads((folder / label / str(calls) / "run.json").read_text())
                    check(all(str(v) == row[k] for k, v in report["client_rusage"].items()),
                          f"client usage {key}")
                data[key] = row
    check(len(data) == len(work) * len(blocks) * (4 if args.sender else 8), "incomplete sample")
    return data


def metrics(row):
    return (float(row["rpc_s"]), int(row["user_us"]) + int(row["system_us"]),
            float(row["server_cpu_s"]), int(row["voluntary"]), int(row["p99_ns"]))


def changes(data, cases):
    for label, before, after in cases:
        for key in work:
            ratios = []
            rates = []
            for b in blocks:
                a, c = [data[key, b, *arm] for arm in (before, after)]
                rates.append((float(a["rpc_s"]), float(c["rpc_s"])))
                ratios.append([y / x for x, y in zip(metrics(a), metrics(c), strict=True)])
            speed, *costs = zip(*ratios)
            delta = [f"{100 * (median(x) - 1):+.1f}%" for x in costs]
            if int(a["calls"]) < 10_000:
                delta[-1] = "—"
            yield [label, f"{key[0]} × {key[1]}", *(f"{median(x):,.0f}" for x in zip(*rates)),
                   f"{median(speed):.3f}×", f"{sum(x > 1 for x in speed)}/8", *delta]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--sender", action="store_true")
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    parser.add_argument("--runs", type=Path, help="also check a local replay directory")
    parser.add_argument("--connections", type=int, choices=[1, 4], default=1, help="client trials only")
    args = parser.parse_args()
    data = load(args)
    if args.sender:
        cases = [(s, (("before", s), args.connections), (("native", s), args.connections)) for s in ENDPOINTS]
        headings = ["Server", "Work", "Stock", "Shared" if args.connections == 1 else "Picker"]
    else:
        cases = [(" → ".join(p), (p, 1), (p, 4)) for p in product(ENDPOINTS, repeat=2)]
        headings = ["Client → server", "Work", "One", "Four"]
    tables["table"]([*headings, "Rate", "Wins", "Client CPU", "Server CPU", "Switches", "p99"],
                    changes(data, cases))
