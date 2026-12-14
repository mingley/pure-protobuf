"""Count wins and losses by generated operation, using unrounded ratios."""
from collections import defaultdict
import re

import short
import report


def main():
    hashes, _ = report.work(short.HERE)
    runs = report.read_times(short.HERE, hashes)
    counts = defaultdict(list)
    for case in short.suite.cases:
        op = re.search(r"(readedit|forward|parse|first|again|hot|cached|read)\d+$", case)
        if not op:
            raise ValueError(f"unclassified case {case}")
        for shape in short.suite.shapes(case):
            for build in report.BUILDS:
                ratios = [report.versus_prost(run["rows"], case, shape, build, clock)
                          for run in runs for clock in (1, 2)]
                counts[op[1], build].append((min(ratios) >= 3, max(ratios) < 1))
    print("A win requires >=3x Prost on both clocks and CPUs. A loss trails on all four.")
    print("operation   cases  old wins  new wins  old losses  new losses")
    for key in sorted({op for op, _ in counts}):
        old, new = [counts[key, b] for b in report.BUILDS]
        values = [sum(row[i] for row in rows) for i in (0, 1) for rows in (old, new)]
        print(f"{key:10} {len(old):6}", *(f"{v:9}" for v in values[:2]),
              *(f"{v:11}" for v in values[2:]))


if __name__ == "__main__":
    main()
