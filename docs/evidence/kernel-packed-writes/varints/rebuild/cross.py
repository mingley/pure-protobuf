"""Recheck the unchanged size path, rotating both builds on the same CPU."""
from itertools import permutations
import json
import os
from pathlib import Path
from random import Random
from statistics import median
import subprocess
import sys

ARMS = ('first_old', 'first_new', 'clean_old', 'clean_new')
BLOCKS, COUNT = 512, 1024

def jobs():
    orders = list(permutations(ARMS))
    Random(525860).shuffle(orders)
    return orders

def capture(first, clean):
    assert len(os.sched_getaffinity(0)) == 1
    data = first / 'data/varint'
    assert data.read_bytes() == (clean / 'data/varint').read_bytes()
    for order in jobs():
        row = {}
        for name in order:
            root = first if name.startswith('first') else clean
            arm = 'base' if name.endswith('old') else 'final'
            row[name] = list(map(int, subprocess.check_output(
                [root / arm / 'control', data, str(BLOCKS), str(COUNT)]).split()))
        print(json.dumps(row, separators=(',', ':')), flush=True)

def report(path):
    rows = [json.loads(s) for s in path.read_text().splitlines()]
    for row, order in zip(rows, jobs(), strict=True):
        assert tuple(row) == order
        for cpu, p50, p99 in row.values():
            assert cpu > 0 and 0 < p50 <= p99
    for build in ('first', 'clean'):
        times = [[r[build + '_' + arm][0] / (BLOCKS * COUNT) for r in rows]
                 for arm in ('old', 'new')]
        ratios = [b/a for a,b in zip(*times)]
        print(build, 'ns', *(round(median(t),2) for t in times),
              'change %', round((median(ratios)-1)*100,2),
              'faster', sum(v < 1 for v in ratios), '/', len(ratios))

if __name__ == '__main__':
    if sys.argv[1] == '--capture':
        capture(*map(Path,sys.argv[2:]))
    else:
        report(Path(sys.argv[1]))
