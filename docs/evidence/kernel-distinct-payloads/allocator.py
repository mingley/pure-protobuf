"""Report the same freshly built deep copies with jemalloc on every arm."""
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

study = run_path("docs/evidence/kernel-byte-payloads/table.py")
sizes = study["SIZES"]["extras"]


def extra(root):
    rows = [study["block"](root / phase / "jemalloc", sizes) for phase in ("first", "repeat")]
    if rows[0] == rows[1] or any(
        study["block"](root / phase / "clone/extras", sizes) in rows
        for phase in ("first", "repeat")
    ):
        raise ValueError("duplicate allocator or primary capture")
    return rows[0] + rows[1]


def report(root):
    data = extra(root)
    print("# Deep clone and drop with jemalloc 5.3.0\n")
    print("Median CPU ns per operation. Paired ratios above 1 favor pbrs.")
    print("Two builds, all 24 orders in each. [Default allocator](table.md).\n")
    print("| Input | Prior Rust | pbrs | C upb | Prior / new | Repeat / new | C / new | C / new wall p99 | ≥1.5× |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, n in sizes.items():
        rows = [r for r in data if r["case"] == name]
        cpu = " | ".join(f"{median(r[a][0] for r in rows)/(256*n):,.1f}"
                         for a in ("base", "fast", "upb"))
        ratios = " | ".join(f"{study['ratio'](rows, k):.3f}×" for k in ("base", "again", "upb"))
        hits = sum(2*r["upb"][0] >= 3*r["fast"][0] for r in rows)
        print(f"| {name} | {cpu} | {ratios} | {study['ratio'](rows, 'upb', 2):.3f}× | {hits}/48 |")


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
