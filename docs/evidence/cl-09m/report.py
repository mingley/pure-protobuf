#!/usr/bin/env python3
"""Validate all windows, then summarize the stop check without omitting outliers."""
from collections import defaultdict
import json
from pathlib import Path
import re
from statistics import median
import sys

import pilot as p
import stack


def read(file, cases):
    rows = [json.loads(line) for line in file.read_text().splitlines()]
    for row, case in zip(rows, cases, strict=True):
        p.check(all(row[k] == v for k, v in case.items()), f"missing or shifted {case}")
    return rows


def timing(out):
    p.check(not (out / "failure.json").exists(), "failed capture")
    m = json.loads((out / "manifest.json").read_text())
    p.check(m["baseline"] == p.BASE and m["source"] == p.SOURCES and m["probe"] == p.PROBE,
            "input pins")
    p.check(set(m["executable"]) == set(p.SOURCES)
            and len(set(m["executable"].values())) == 2
            and all(re.fullmatch("[a-f0-9]{64}", h) for h in m["executable"].values()), "binaries")
    n, blocks = m["n"], m["blocks"]
    p.check(1024 <= n <= 8192 and blocks in (3, 6) and m["warm"] == p.WARM
            and m["name_bytes"] == p.WIDTH and m["server"] != m["client"], "settings")
    rows = read(out / "rows.jsonl", p.schedule(blocks))
    groups = defaultdict(lambda: [dict() for _ in range(blocks)])
    sizes = defaultdict(set)
    for r in rows:
        p.validate(r, n)
        sizes[r["op"]].add(r["future_bytes"])
        groups[r["op"], r["cap_us"], r["offer_us"]][r["block"]][r["role"]] = r
    p.check(all(len(s) == 1 for s in sizes.values()), "peer future layout")
    print(f"{len(rows):,} windows, {n * len(rows):,} verified RPCs + {p.WARM * len(rows):,} warmups,"
          f" {sum(x['errors'] for x in rows)} errors")
    print(f"cgroup throttled during {sum(x['nr_throttled'] > 0 for x in rows)} windows")
    paced = [r for r in rows if r["offer_us"]]
    lag = sum(r["lag99_ns"] * 10 > r["p50_ns"] for r in paced)
    print(f"p99 lag > 10% of p50 in {lag}/{len(paced)} paced windows,"
          f" {sum(r['late'] for r in paced):,}/{len(paced)*n:,} lagged at least an interval")
    for period in (250, 0):
        label = f"{1000000 // period:,}/s scheduled" if period else "Closed, single flight"
        print(f"\n{label}. Client CPU in µs/RPC, diagnostic p99 in µs, lower costs favor trial.")
        print("| RPC | Cap | CPU B → T | T/B | A/A range | Beats both | p99 B → T | T/B | A/A range | Beats both | RSS KiB B → T |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for op, cap, step in p.CELLS:
            if step != period:
                continue
            g = groups[op, cap, step]
            fields = [op, "5 s" if cap else "none"]
            for key, div in (("cpu_ns", n * 1000), ("p99_ns", 1000), ("rss_kib", 1)):
                b, t, a = [[x[role][key]/div for x in g] for role in p.ROLES]
                fmt = ".2f" if key == "cpu_ns" else ".0f"
                fields.append(f"{median(b):{fmt}} → {median(t):{fmt}}")
                if key != "rss_kib":
                    aa = [z/x for x, z in zip(b, a)]
                    wins = sum(y < min(x, z) for x, y, z in zip(b, t, a))
                    fields.extend([f"{median(y/x for x, y in zip(b, t)):.3f}",
                                   f"{min(aa):.3f}–{max(aa):.3f}", f"{wins}/{blocks}"])
            print("| " + " | ".join(fields) + " |")


def stacks(file):
    rows = read(file, stack.schedule())
    p.check(len({r["tool"] for r in rows}) == 1, "stack tool")
    sizes = defaultdict(dict)
    for r in rows:
        p.check(r["tool"].startswith("valgrind-"), "unexpected instrument")
        p.check((r["ok"], r["calls"], r["errors"]) == (8, 10, 0), "instrumented RPC count")
        samples = r["stack_bytes"]
        p.check(len(samples) > 1 and all(type(v) is int and v >= 0 for v in samples)
                and max(samples) > 0, "stack samples")
        sizes[r["op"], r["cap_us"]][r["role"]] = max(samples)
    print(f"\n{rows[0]['tool']} client high-water samples in bytes, {8*len(rows)}"
          f" verified RPCs + {2*len(rows)} warmups")
    for (op, cap), s in sizes.items():
        print(f"{op} {'5 s' if cap else 'none'} {s['base']} → {s['candidate']}")


if __name__ == "__main__":
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
    timing(root)
    stacks(root / "stack.jsonl")
