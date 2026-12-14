"""Reproduce the PK-04bl comparison using the PK-04bk paired runner and checks."""
import argparse
from contextlib import redirect_stdout
from statistics import median
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-reservation-20261214"))
import measure as m
import report

m.collect.BASE = report.BASE = "c77fbe0fa8a16105f9a42baed7711fd31db05e22"
tags = ("low", "high")
m.CORE = [f"share{k}after{n}" for k in tags for n in (4, 8, 32)]
controls = [f"share{k}{side}{n}" for k in tags for side, counts in (
    ("only", (1, 2, 3, 4, 5, 8, 16, 32, 64, 256)),
    ("after", (1, 2, 3, 5, 6, 7, 9, 16, 64, 128, 256)),
    ("before", (4, 32)), ("emptyafter", (4, 32)), ("varyafter", (4, 32)),
    ("plusone", (3, 4)), ("split", (4, 8, 32)), ("double", (4, 32)),
) for n in counts]
controls += [f"slice{k}after{n}" for k in tags for n in (4, 32)]
m.PROFILES = [(c, "parse") for c in m.CORE + controls]
edits = [f"share{k}after{n}" for k in tags for n in (4, 32)]
m.PROFILES += [(c, op) for c in edits for op in ("read", "write", "append", "merge", "clone")]
m.PROFILES += [(f"share{k}{side}{n}", op) for k in tags for side in ("split", "double")
               for n in (4, 32) for op in ("append", "merge")]
m.ALLOC = [(case, op) for k in tags for owner in ("share", "slice")
           for side, counts in (("after", (1, 2, 3, 4, 5, 6, 8, 16, 32, 64, 256)),
                                ("before", (4, 8, 32, 256)), ("plusone", (3, 4, 32)),
                                ("split", (4, 8, 32)), ("double", (4, 32)))
           for n in counts for case in [f"{owner}{k}{side}{n}"]
           for op in ("parse", "merge", "append", "clone") if (case, op) not in m.PROFILES]
m.TIMED = m.PROFILES

# Keep the PK-04bk summary and use the same clocks and work checks for the new matrix.
import time_runs as timing
import compare
timing.TAILS = [(c, op) for c in edits for op in ("read", "write")]

def summary(folder):
    """Check both CPU assignments, then separate CPU and elapsed ratios."""
    rows = []
    for swap, label in [(False, "times"), (True, "swap")]:
        with redirect_stdout(None):
            compare.report(folder, None, swap)
        for link in m.LINKS:
            rows.append(m.load(folder / f"{label}-{link}.json.gz")["rows"])

    print("| Case | Previous CPU | Previous elapsed | Prost CPU | Prost elapsed |")
    print("| --- | ---: | ---: | ---: | ---: |")
    for case, op in m.TIMED:
        spans = []
        for peer in m.collect.PEERS:
            controls = ("base",) if peer == "pbrs" else timing.BUILDS
            for clock in (0, 1):
                ratios = []
                for row in rows:
                    current = row[timing.key(case, op, "bounded", "pbrs")]
                    paired = []
                    for label in controls:
                        other = row[timing.key(case, op, label, peer)]
                        paired.append(median(a[clock] / b[clock] for a, b in zip(other, current)))
                    ratios.append(min(paired))
                spans.append(compare.span(ratios))
        print(f"| {case} {op} | " + " | ".join(spans) + " |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--summary", action="store_true")
    mode.add_argument("--capture", action="store_true")
    mode.add_argument("--collect", nargs=2, type=int, metavar="CPU")
    parser.add_argument("--swap", action="store_true")
    parser.add_argument("--results", type=Path, default=HERE)
    parser.add_argument("--case", choices=sorted({c for c, _ in m.TIMED}))
    args = parser.parse_args()
    if args.summary:
        if args.swap or args.case:
            parser.error("--summary covers every case and both CPU assignments")
        summary(args.results)
    elif args.capture:
        m.capture()
        m.check(Path("."))
    elif args.collect:
        for link, cpu in zip(m.LINKS, args.collect, strict=True):
            timing.record(link, cpu, args.swap)
    else:
        compare.report(args.results, args.case, args.swap)
