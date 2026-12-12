"""Shortlisting only. Use the full paired suite for performance decisions."""
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess

ITEMS = {
    'controls': [
        ('parse', 256, 100000), ('cachedlarge', 256, 600000),
        ('readnegative', 1, 100000), ('readnegative', 16, 100000),
        ('readlarge', 2, 100000), ('negative', 256, 40000), ('readnine', 256, 5000),
    ],
    'segments': [
        ('parseeight', 16, 40000), ('parsesingle', 16, 130000),
        ('parsesingle', 256, 30000), ('readsingle', 16, 65000),
        ('appendsingle', 16, 45000), ('appendsingle', 256, 6000),
    ],
}
groups = [(layout, *item) for layout, cases in ITEMS.items() for item in cases]


def capture():
    os.sched_setaffinity(0, {max(os.sched_getaffinity(0))})
    rng = random.Random(3104)
    data = {str(g): [] for g in groups}
    for i in range(10):
        for g in rng.sample(groups, len(groups)):
            layout, op, n, count = g
            result = {}
            for label in ['base', 'trial'][::1 if i % 2 else -1]:
                binary = Path(layout) / (label + '.time')
                row = subprocess.check_output([binary, 'pbrs', op, str(n), str(count)], text=True)
                result[label] = [int(x) for x in row.split(',')[:2]]
            data[str(g)].append(result)
    with Path('screen.json').open('x') as out:
        json.dump(data, out)
        out.write('\n')


if __name__ == '__main__':
    import sys
    if sys.argv[1:] == ['--capture']:
        capture()
    else:
        for file in sys.argv[1:]:
            data = json.loads(Path(file).read_text())
            for g in groups:
                pairs = data[str(g)]
                if len(pairs) != 10:
                    raise ValueError(g)
                ratios = [p['base'][0] / p['trial'][0] for p in pairs]
                print(g[1], g[2], round(median(ratios), 3), sum(r > 1 for r in ratios))
