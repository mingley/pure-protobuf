"""Measure generated packed reads and parse/drop controls against the same Prost build."""
import argparse
import csv
import gzip
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-construction-20261211'))
import measure


def compare_peers(path):
    """Show both pbrs revisions against the faster Prost in each pair."""
    opener = gzip.open if path.suffix == '.gz' else open
    times = {}
    with opener(path, 'rt', newline='') as data:
        for row in csv.DictReader(data):
            if row['mode'] == 'cpu':
                key = row['case'], int(row['block']), row['variant'], row['peer']
                times[key] = int(row['cpu_ns']) / int(row['iters'])
    print('case            Prost base/new   faster Prost/base (at 3x)   faster Prost/new (at 3x)')
    for case in measure.CASES:
        controls, old, new = [], [], []
        for block in range(measure.MODES['cpu']):
            a = times[case, block, 'base', 'prost']
            b = times[case, block, 'new', 'prost']
            controls.append(a / b)
            old.append(min(a, b) / times[case, block, 'base', 'pbrs'])
            new.append(min(a, b) / times[case, block, 'new', 'pbrs'])
        print(f'{case:16} {median(controls):8.3f} '
              f'{median(old):16.3f} {sum(x >= 3 for x in old):4}/{len(old)} '
              f'{median(new):18.3f} {sum(x >= 3 for x in new):4}/{len(new)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    parser.add_argument('--long', action='store_true')
    args = parser.parse_args()

    # Keep the warm getter, fresh parse/drop and fresh parse + sum separate.
    measure.CASES = {
        'parse1': 90000, 'parse256': 25000, 'large256': 5000, 'negative256': 9000,
        'cachedlarge256': 160000, 'readrange256': 3200, 'readlarge256': 3200,
        'readlarge16': 22000, 'readlarge2': 60000,
        'readnegative1': 70000, 'readnegative16': 28000, 'readnegative256': 4000,
        'readparse256': 25000, 'readones256': 25000, 'readpairs256': 20000,
        'readmixed256': 10000, 'readvaried256': 8000, 'readblend256': 6500,
    }
    for width in ('five', 'six', 'seven', 'eight', 'nine'):
        measure.CASES['read' + width + '256'] = 3000
    if args.long:
        measure.MODES = {'cpu': 16}
        measure.CASES = {case: n * 4 for case, n in measure.CASES.items()}
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    compare_peers(args.file)


if __name__ == '__main__':
    main()
