"""Measure or replay generated field-6 cases at the two retention boundaries."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-field-group-20261214"))
import collect

# Configure the PK-04ap harness before importing its reader, which derives
# the expected rows from the case table. Each case compares the same schema.
collect.BASE = "5fbd98ff32b66c64c3a52660b8d5416ecbb9f835"
cases = {}
for owner in ("", "share"):
    for op, count in dict(parse=32000, read=32000, cached=100000, readedit=12000,
                          cycle=12000, fullforward=4000, splitread=5500).items():
        cases[owner + op + ("16" if op in ("fullforward", "splitread") else "1")] = count
    for group in ("edge", "over", "below", "at"):
        for op in ("parse", "read"):
            cases[owner + group + op + "1"] = 12000
for group in ("edge", "over", "below", "at"):
    for op in ("cycle", "forward", "readedit"):
        cases[f"share{group}{op}1"] = 7000
    for op in ("parse", "read", "cycle"):
        cases[f"selectedshare{group}{op}1"] = 12000
for n in (2, 3, 16):
    for group in ("edge", "over", "at"):
        cases[f"share{group}parse{n}"] = 12000
    cases[f"shareoverread{n}"] = 12000
cases.update(sharelargeparse1=2000, sharelargeforward1=400, shareread2=32000,
             shareparse0=40000, read0=40000, shareovercached1=100000)


def shapes(case):
    return ("selected",) if case.startswith("selected") else ("rpc",)


collect.CASES = cases
collect.shapes = shapes


def main():
    command = sys.argv.pop(1) if len(sys.argv) > 1 else "report"
    if command == "collect":
        return collect.main()

    import report
    report.HERE = HERE
    if command == "report":
        return report.main()
    if command != "recheck":
        raise SystemExit("use study.py report, collect or recheck with --help")

    import recheck
    recheck.BINS = dict(old="./old/field.time", new="./new/field.time",
                        old2="./old/mirror", new2="./new/mirror")
    recheck.KEYS = [case + "/pbrs/" + shapes(case)[0] for case in cases]
    recheck.ROUNDS = 10
    recheck.main()


if __name__ == "__main__":
    main()
