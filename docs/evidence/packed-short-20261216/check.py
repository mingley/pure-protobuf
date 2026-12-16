"""Replay the exact generated packed-ID operations, including longer A/A/B controls."""
import json
import os
from pathlib import Path
import sys

from common import measure as m
import controls
from times import CASES

if not __debug__:
    raise SystemExit("Run without -O")
capture = "--capture" in sys.argv
cases = {**m.CASES, **CASES}
assert len(cases) == 22
m.CASES = cases
m.MODES = {"cpu": 16}


def costs(arm):
    path = Path(arm + "-cost.json")
    if capture:
        data = {}
        for case in cases:
            a = m.sample(arm, "pbrs", case, "alloc", 0)
            assert m.sample(arm, "pbrs", case, "alloc", 1) == a
            totals = [m.sample(arm, "pbrs", case, "ir", i)[-1] for i in (0, 1)]
            data[case] = dict(calls=int(a[3])/a[0], bytes=int(a[4])/a[0],
                              instructions=(totals[1]-totals[0])/500, totals=totals)
        path.write_text(json.dumps(data, indent=1) + "\n")
    rows = json.loads(path.read_text())
    assert list(rows) == list(cases)
    for r in rows.values():
        a, b = r["totals"]
        assert (b-a)/500 == r["instructions"] > 0 and min(r["bytes"], r["calls"]) >= 0
    return rows


base, trial = map(costs, ("base", "new"))
for case in cases:
    if case == "segments8" or base[case] != trial[case]:
        print(case, base[case], trial[case])
if capture:
    m.capture(Path("times.csv"), "new")
m.report(Path("times.csv") if capture else Path("times.csv.gz"))

focus = ("segments8", "read16", "read256", "parse16", "parse256", "first16", "cached16", "append16", "set16")
for extra in (False, True):
    if extra:
        if capture:
            Path("recheck").mkdir()
            for arm in ("base", "new"):
                Path(f"recheck/{arm}.time").symlink_to(f"../{arm}.time")
        os.chdir("recheck")
    controls.CASES = tuple(k for k in cases if k not in focus) if extra else focus
    m.CASES = cases
    if capture:
        controls.capture()
    controls.report()
