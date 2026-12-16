"""Rerun possible regressions with four times the operations per timing sample."""
from pathlib import Path
import sys

from table import HERE, controls, ratio


if __name__ == "__main__":
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
    print("# Longer controls\n")
    print("Four times the batch size, all 24 orders. Ratios above one favor pbrs.")
    print("The main [table](table.md) uses only the original batch sizes.\n")
    print("| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |")
    print("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for mode, suite, sizes, runs in controls(root, sys.argv[2:] == ["measure"]):
        for name, n in sizes.items():
            rows = [r for r in runs if r["case"] == name]
            ratios = " | ".join(f"{ratio(rows, a):.3f}×" for a in ("base", "again", "upb"))
            hits = sum(2*r["upb"][0] >= 3*r["fast"][0] for r in rows)
            print(f"| {mode} | {suite} | {name} | {n} | {ratios} | {hits}/24 |")
