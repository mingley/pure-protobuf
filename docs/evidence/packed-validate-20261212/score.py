"""Summarize both clocks using the faster linked Prost per block and clock."""
import csv
import gzip
from pathlib import Path
from statistics import median
import sys


def timings(folder, sample, count):
    path = folder / (sample + '.csv')
    if not path.exists():
        path = path.with_suffix('.csv.gz')
    data = {}
    opener = gzip.open if path.suffix == '.gz' else open
    with opener(path, 'rt', newline='') as f:
        for row in csv.DictReader(f):
            if row['mode'] != 'cpu':
                continue
            key = row['case'], int(row['block']), row['variant'], row['peer']
            if key in data:
                raise ValueError(f'duplicate sample {key}')
            data[key] = tuple(int(row[k]) / int(row['iters']) for k in ('cpu_ns', 'wall_ns'))
    cases = sorted({key[0] for key in data})
    if len(cases) != count or len(data) != count * 16 * 4:
        raise ValueError(f'incomplete timings in {path}')

    def ratio(a, b):
        return tuple(median(x[i] / y[i] for x, y in zip(a, b, strict=True)) for i in (0, 1))

    print(folder.parent.name, folder.name, sample)
    print('case           pbrs gain      vs faster Prost  Prost control   (CPU, elapsed)')
    target, losses, slower, drift = set(), set(), set(), set()
    for case in cases:
        def series(variant, peer):
            return [data[case, i, variant, peer] for i in range(16)]
        base, new = (series(v, 'pbrs') for v in ('base', 'new'))
        a, b = (series(v, 'prost') for v in ('base', 'new'))
        faster = [tuple(map(min, x, y)) for x, y in zip(a, b, strict=True)]
        change = ratio(base, new)
        speed = ratio(faster, new)
        control = ratio(a, b)
        print(f'{case:15}', *(f'{n:7.4f}' for n in change + speed + control))
        if min(change) < 1 / 1.01:
            slower.add(case)
        if min(speed) >= 3:
            target.add(case)
        if min(speed) < 1:
            losses.add(case)
        if max(abs(x - 1) for x in control) > 0.02:
            drift.add(case)
    print(f'3x {len(target)}/{count}, below parity {len(losses)}, '
          f'Prost shift over 2% {len(drift)}, pbrs time over 1% worse {sorted(slower)}')
    return target, losses


if __name__ == '__main__':
    for root in sys.argv[1:]:
        for group, size in [('controls', 23), ('segments', 24)]:
            a, b = [timings(Path(root) / group, run, size) for run in ('paired', 'long')]
            print('3x in both', sorted(a[0] & b[0]))
            print('below parity in both', sorted(a[1] & b[1]))
