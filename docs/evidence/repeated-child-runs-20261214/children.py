"""Reproduce the PK-04bk comparison using the PK-04bh paired runner and checks."""
import argparse
from contextlib import redirect_stdout
from statistics import median
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-reservation-20261214"))
import measure as m
import report

m.collect.BASE = report.BASE = "f1a347bc56acce9e0fef613197e640de4997e7dc"
m.CORE = [f"share{k}after{n}" for k in ("low", "high") for n in (1, 2, 3)]
controls = [f"share{k}only{n}" for k in ("low", "high") for n in (1, 2, 3, 4, 5, 32, 256)]
controls += [f"share{k}after{n}" for k in ("low", "high") for n in (4, 5, 6, 8, 16, 32)]
controls += [f"share{k}{shape}" for k in ("low", "high")
             for shape in ("before2", "before32", "emptyafter2", "varyafter32")]
controls += ["slicelowafter2", "slicehighafter2", "slicehighafter32"]
m.PROFILES = [(c, "parse") for c in m.CORE + controls]
edits = [f"share{k}after{n}" for k in ("low", "high") for n in (2, 3, 4, 5, 32)]
m.PROFILES += [(c, op) for c in edits
               for op in ("read", "write", "append", "merge", "clone")]
m.ALLOC = [(case, op) for k in ("low", "high") for owner in ("share", "slice")
           for side in ("after", "before") for n in (1, 2, 3, 4, 5, 32)
           for case in [f"{owner}{k}{side}{n}"] for op in ("parse", "merge", "append", "clone")
           if (case, op) not in m.PROFILES]
m.TIMED = m.PROFILES

# Import after setting the matrix so the runner and the verifier see the same cases.
import time_runs as timing
import compare

timing.TAILS = [(c, op) for c in edits if not c.endswith("5") for op in ("read", "write")]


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
