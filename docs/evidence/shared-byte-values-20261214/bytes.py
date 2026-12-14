"""Reproduce the PK-04bi comparison using the PK-04bh paired runner and checks."""
import argparse
from contextlib import redirect_stdout
from statistics import median
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-reservation-20261214"))
import measure as m
import report

m.collect.BASE = report.BASE = "5f8fdadf1084301c3ea1bf43de6c6f289084c4b9"
m.CORE = [f"sharebytes{side}{n}" for side in ("after", "only") for n in (2, 4, 32)]
controls = ["sharebytesafter0", "sharebytesafter1", "sharebytesonly256",
            "sharebytesbefore32", "sharebytesvaryafter32", "slicebytesafter32",
            "sharebytesemptyafter32", "sharebytespairafter32", "sharebytesshortafter32",
            "sharebytesbelowonly2", "sharebyteslimitonly2"]
m.PROFILES = [(c, "parse") for c in m.CORE + controls]
m.PROFILES += [(c, op) for c in m.CORE if not c.endswith("4") for op in ("read", "write")]
m.ALLOC = [(c, op) for c in controls if c != "sharebytesafter0" for op in ("read", "write")]
m.TIMED = m.PROFILES + [("sharebytespairafter32", "read"), ("sharebytesvaryafter32", "read")]

# Import after setting the matrix so the runner and the verifier see the same cases.
import time_runs as timing
import compare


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
