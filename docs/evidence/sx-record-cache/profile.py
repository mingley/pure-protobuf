"""Collect 8 Callgrind windows and cold and warm requests per operation."""
import json
from pathlib import Path
import re
import sys

# prepare.sh generates measure.py in the working directory.
sys.path.insert(0, str(Path.cwd()))
from measure import DATA, MODES, run


def requests(folder, peer, mode, n):
    calls, size, reps = map(int, run(folder / "count", DATA, peer, mode, n).split())
    assert reps == n
    return calls, size


folder, peer = Path(sys.argv[1]), sys.argv[2]
stats, allocations = {}, {}
for mode in MODES:
    first = requests(folder, peer, mode, 1)
    total = requests(folder, peer, mode, 5)
    warm = [(y - x) / 4 for x, y in zip(first, total)]
    allocations[mode] = dict(first=first, five=total, next_four_mean=warm)
    trace = folder / f"{peer}-{mode}.cg"
    if "--reuse-profiles" not in sys.argv[3:]:
        run("valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
            "--toggle-collect=*record_window", "--compress-pos=no", "--compress-strings=no",
            "--separate-callers=32", f"--callgrind-out-file={trace}",
            folder / "time", DATA, peer, mode, 8)
    ir = int(re.search("^summary: (.*)$", trace.read_text(), re.M)[1])
    assert ir > 0
    stats[mode] = dict(calls=first[0], bytes=first[1], ir=ir / 8)
    print(mode, *first, *warm, ir / 8, flush=True)

# Keep each operation on one line for side-by-side reviews.
for suffix, data in [("", stats), ("-alloc", allocations)]:
    rows = [f"  {json.dumps(mode)}: {json.dumps(row)}" for mode, row in data.items()]
    (folder / f"{peer}{suffix}.json").write_text("{\n" + ",\n".join(rows) + "\n}\n")
