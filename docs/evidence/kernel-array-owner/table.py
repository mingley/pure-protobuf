"""Replay the paired fresh-parse table from the repository root."""
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

FIELDS = {"f2": "fixed32", "f3": "fixed64", "f4": "float", "f5": "double",
          "f6": "bool", "f16": "sfixed32", "f2048": "sfixed64"}
CASES = {"scalar": "uint64 set to 7", "blob": "1,024 B extra",
         "suffix": "2 fixed32 + 12 B extra", "suffix-wide": "1 sfixed64 + 60 B extra",
         "varint": "120 mixed-width int64s", "negative-first": "11 int64s, negative first",
         "long-pair": "2 wide int64s", "small-long-pair": "1 small and 2 wide int64s",
         "single": "Single bytes field · 128 B"}


def label(schema, case):
    if case == "empty":
        return "Empty packed message" if schema == "ordinary" else "Empty byte message"
    if case in CASES:
        return CASES[case]
    field, _, n = case.partition("-")
    if field in FIELDS:
        return f"{FIELDS[field]} × {n}"
    if field == "mixed":
        return f"Mixed, {n} per fixed field"
    if field.startswith("labels"):
        return f"Bytes + strings · {field[6:]} × (8 B + 12 B)"
    kind = {"b": "Bytes", "s": "Strings"}[field[0]]
    return f"{kind} · {int(field[1:]):,} × {n} B"


def rows(root):
    reader = run_path("docs/evidence/kernel-packed-decode/timing.py")
    strings = run_path("docs/evidence/kernel-byte-headers/bytes_timing.py")["timing"].SIZES
    for schema, sizes in (("ordinary", reader["SIZES"]), ("bytes", strings)):
        main, repeat = (reader["read"](root / phase / schema, sizes) for phase in ("run", "repeat"))
        if main == repeat:
            raise ValueError(f"duplicate {schema} capture")
        for case, n in sizes.items():
            runs = [r for r in main + repeat if r["case"] == case]
            if len(runs) != 48 or any(type(r["n"]) is not int or any(type(x) is not int
                                     for k in reader["ARMS"] for x in r[k]) for r in runs):
                raise ValueError(f"invalid counters for {case}")
            ns = [median(r[k][0] for r in runs) / (256 * n) for k in ("base", "fast", "upb")]
            ratios = [[r[k][0] / r["fast"][0] for r in runs] for k in ("base", "upb")]
            times = " | ".join(f"{value:,.1f}" for value in ns)
            speed = " | ".join(f"{median(values):.3f}×" for values in ratios)
            hits = sum(value >= 1.5 for value in ratios[1])
            yield f"| {label(schema, case)} | {times} | {speed} | {hits}/48 |"


if __name__ == "__main__":
    table = list(rows(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent))
    if len(table) != 44:
        raise ValueError("expected 21 packed and 23 byte cases")
    print("# Google-generated Rust kernel vs C upb 35.1")
    print()
    print("[How to reproduce](README.md) · [All benchmarks](../../benchmarks/README.md)")
    print()
    print("Times are median CPU nanoseconds per parse and drop. Stock Rust is")
    print("`61b9ac3` and current Rust is `df454c0`. A ratio above 1× favors")
    print("current Rust. Ratios use the median of paired times. The last column")
    print("counts pairs reaching 1.5× C across two builds on one host.")
    print()
    print("| Fresh parse and drop | Stock Rust ns | Current Rust ns | C upb ns | Stock / current | C / current | ≥1.5× C |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    print(*table, sep="\n")
