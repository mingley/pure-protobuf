"""Summarize every paired run of the decoder probe."""
import csv
import sys
from collections import defaultdict
from statistics import median
from measure import CASES, FIELDS

groups = defaultdict(dict)
digests = {}
with open(sys.argv[1]) as stream:
    for row in csv.DictReader(stream):
        arm, key = row["arm"], (row["mode"], int(row["width"]), int(row["split"]))
        assert arm in ("before", "after") and key in CASES
        assert digests.setdefault(arm, row["sha256"]) == row["sha256"]
        block = int(row["block"])
        assert block in range(6) and (block, arm) not in groups[key]
        assert int(row["order"]) == ((block + CASES.index(key) + (arm == "after")) % 2)
        assert int(row["cycles"]) == (1_000_000 if key[0] == "cold" else 1000)
        assert int(row["cpu"]) == 2
        groups[key][block, arm] = row
assert len(set(digests.values())) == 2
print("""# Decoder results

Each pair is before / trial. Counters apply to one verified cycle.
CPU is median process ns per frame over six blocks. Peak is median
child high-water RSS in KiB. A win counts lower CPU per frame in a
paired block. [Limitations](README.md) · [Samples](results.csv)

| Mode | Frame B | Split B | Frames | Wire B | Window B | Reads | Scratch B | Prefix copied B | Unclassified move B | Grew | CPU ns | Wins | Peak KiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|""")
for key in CASES:
    samples = groups[key]
    before, after = arms = [[samples[i, label] for i in range(6)] for label in ("before", "after")]
    cells = list(map(str, key))
    for field in FIELDS:
        counts = [{r[field] for r in series} for series in arms]
        if field in ("wire_bytes", "frames", "window"):
            assert counts[0] == counts[1] and len(counts[0]) == 1
            cells.append(next(iter(counts[0])))
        else:
            cells.append(" / ".join(",".join(sorted(v, key=int)) for v in counts))
    cpu = [[float(r["cpu_ns_frame"]) for r in series] for series in arms]
    assert all(x > 0 for series in cpu for x in series)
    cells.append(" / ".join(f"{median(series):.2f}" for series in cpu))
    cells.append(f"{sum(b < a for a, b in zip(*cpu))}/6")
    cells.append(" / ".join(f"{median(int(r['child_peak_kib']) for r in series):.0f}" for series in arms))
    print("|", " | ".join(cells), "|")
