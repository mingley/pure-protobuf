"""Repeat generated scalar operations and length controls in six orders on three CPUs."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-output-20261212"))
import peers

FIXED = [(op, w, count) for op, count in (
    ("setsize", 4_000_000), ("setbuffer", 1_500_000), ("scalar", 800_000),
) for w in range(1, 11)]
FIXED.extend((op, w, count) for op, count in (
    ("set", 8_000_000), ("size", 8_000_000), ("buffer", 1_500_000),
    ("owned", 800_000), ("batch", 12_000),
) for w in (1, 2, 8, 9, 10))
FIXED.extend([
    ("name", 1, 500_000), ("name", 128, 500_000), ("map", 127, 200_000),
    ("emit", 64, 60_000), ("first", 64, 25_000), ("warm", 64, 350_000),
])


def paired_report(rows):
    peers.report(rows)
    print("Median CPU ns and trial wins. Ratio = paired Prost / original pbrs, higher is better.")
    print("| Case | Input | pbrs | Trial | Prost | Trial wins | Ratio | ≥3× |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for op, width, count in peers.CASES:
        pairs = [times for _, name, n, _, times in rows if (op, width) == (name, n)]
        wins = sum(t["candidate"][0] < t["base"][0] for t in pairs)
        ratios = [t["prost"][0] / t["base"][0] for t in pairs]
        cpu = [median(t[p][0] / count for t in pairs) for p in peers.compare.PEERS]
        print(f"| {op} | {width} | {cpu[0]:.2f} | {cpu[1]:.2f} | {cpu[2]:.2f} | "
              f"{wins}/{len(pairs)} | {median(ratios):.3f} | "
              f"{sum(r >= 3 for r in ratios)}/{len(pairs)} |")


if __name__ == "__main__":
    peers.CASES = FIXED
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        for binary, digest in json.loads(Path("samples.json").read_text())["binaries"].items():
            if sha256(Path(binary).read_bytes()).hexdigest() != digest:
                raise ValueError(f"{binary} changed")
        with Path("orders.json").open("x") as out:
            data = list(peers.capture())
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads((HERE / "orders.json").read_text())
    paired_report(data)
