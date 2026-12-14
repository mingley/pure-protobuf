"""Run the detached-run trial with the two-link PK-04bh harness."""
import argparse
import csv
from contextlib import redirect_stdout
from statistics import median
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-reservation-20261214"))
import measure as m
import report

m.collect.BASE = report.BASE = "b0796d3396bc2a59c73a87e767397de6c6b795fe"
m.CORE = [f"sharebytes{width}after{n}" for width in ("pair", "short") for n in (4, 32, 128)]
controls = ["sharebytespairafter1", "sharebytespairafter2", "sharebytespaironly32",
            "sharebytespairbefore32", "sharebytespaironly256", "sharebytesmediumafter32",
            "sharebytesmediumafter33", "sharebytesvaryafter32", "slicebytespairafter32",
            "sharebytesemptyafter32", "sharebytesafter32", "sharebytesbelowonly2",
            "sharebyteslimitonly2"]
m.PROFILES = [(c, "parse") for c in m.CORE + controls]
m.PROFILES += [(c, op) for c in m.CORE if not c.endswith("4") for op in ("read", "write")]
m.ALLOC = [(c, op) for c in controls for op in ("read", "write")]
m.TIMED = m.PROFILES + [("sharebytesafter32", "read"), ("slicebytespairafter32", "read")]

import time_runs as timing
import compare


def retained(path, selected):
    with path.open(newline="") as f:
        rows = list(csv.DictReader(f))
    data = {}
    for row in rows:
        key = tuple(row[k] for k in ("count", "first", "payload", "clone"))
        if key in data or row["clone"] not in {"true", "false"}:
            raise ValueError(f"duplicate or invalid survival case {key}")
        if row["pbrs_pins"] != str(int(row["first"]) >= (1 if selected else 4096)).lower():
            raise ValueError(f"unexpected frame lifetime {key}")
        data[key] = (int(row["pbrs_freed"]), int(row["prost_freed"]), row["prost_pins"])
    if len(data) != 30:
        raise ValueError(f"incomplete survival data in {path}")
    return data


def summary(folder, selected):
    timings = []
    for label, swap in [("times", False), ("swap", True)]:
        with redirect_stdout(None):
            compare.report(folder, None, swap)
        for link in m.LINKS:
            timings.append(m.load(folder / f"{label}-{link}.json.gz")["rows"])

    old, trial = [m.check(folder / build / "field")[0] for build in timing.BUILDS]
    print("Candidate:", "Config::bytes" if selected else "detached buffer")
    print("Parse cost, original → candidate. Larger time ratios favor the candidate.")
    print("Case  calls  requested(B)  Ir change  old/new CPU  elapsed  Prost/new CPU  elapsed")
    for case in m.CORE + controls:
        k = f"{case}/pbrs/parse"
        a, b = old[k], trial[k]
        ratios = []
        for peer in m.collect.PEERS:
            builds = ("base",) if peer == "pbrs" else timing.BUILDS
            for clock in (0, 1):
                pairs = []
                for rows in timings:
                    new = rows[timing.key(case, "parse", "bounded", "pbrs")]
                    def ratio(build):
                        other = rows[timing.key(case, "parse", build, peer)]
                        return median(x[clock] / y[clock] for x, y in zip(other, new))
                    pairs.append(min(map(ratio, builds)))
                ratios.append(compare.span(pairs))
        print(case, f"{a[1]:g}→{b[1]:g}", f"{a[2]:g}→{b[2]:g}",
              f"{100*(b[0]/a[0]-1):+.2f}%", *ratios)

    left = retained(folder / "base/retained.csv", False)
    right = retained(folder / "bounded/retained.csv", selected)
    if left.keys() != right.keys():
        raise ValueError("survival cases changed")
    print("Bytes freed replacing survivor. Items, first width, payload, clone, old, new, Prost")
    for key, values in left.items():
        if values[1:] != right[key][1:]:
            raise ValueError(f"Prost lifetime control changed for {key}")
        print(*key, values[0], right[key][0], values[1])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--summary", action="store_true")
    mode.add_argument("--capture", action="store_true")
    mode.add_argument("--collect", nargs=2, type=int, metavar="CPU")
    parser.add_argument("--selected", action="store_true", help="report the public Config::bytes control")
    parser.add_argument("--swap", action="store_true")
    parser.add_argument("--results", type=Path, default=HERE)
    parser.add_argument("--case", choices=sorted({c for c, _ in m.TIMED}))
    args = parser.parse_args()
    if args.selected:
        if args.capture or args.collect:
            parser.error("--selected only applies to reports")
        args.results /= "selected"
    if args.summary:
        if args.swap or args.case:
            parser.error("--summary uses all cases and both CPU assignments")
        summary(args.results, args.selected)
    elif args.capture:
        m.capture()
        m.check(Path("."))
    elif args.collect:
        for link, cpu in zip(m.LINKS, args.collect, strict=True):
            timing.record(link, cpu, args.swap)
    else:
        compare.report(args.results, args.case, args.swap)
