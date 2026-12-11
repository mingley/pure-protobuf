"""Compare generated full reads and owned parse controls in the packed-field harness."""
import argparse
from pathlib import Path
import csv
import gzip
from statistics import median
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-construction-20261211'))
import measure

measure.CASES = {
    'readnegative1': 80000, 'readnegative2': 60000, 'readnegative16': 30000,
    'readnegative256': 4000, 'readwide256': 4000, 'readblend256': 6500,
    'readmixed256': 10000, 'readvaried256': 8000,
    'readones256': 25000, 'readpairs256': 25000, 'readparse256': 25000,
    'parse1': 100000, 'mixed256': 20000, 'negative256': 10000,
}


def check_peer_variation(path):
    """A second view for spotting apparent wins caused by a slower Prost build."""
    values = {}
    opener = gzip.open if path.suffix == '.gz' else open
    with opener(path, 'rt', newline='') as data:
        for row in csv.DictReader(data):
            if row['mode'] == 'cpu':
                key = row['case'], int(row['block']), row['variant'], row['peer']
                values[key] = int(row['cpu_ns']) / int(row['iters'])
    print('case            Prost base/new   faster Prost/new pbrs   pairs at 3x')
    for case in measure.CASES:
        ratios, controls = [], []
        for i in range(measure.MODES['cpu']):
            base = values[case, i, 'base', 'prost']
            new = values[case, i, 'new', 'prost']
            controls.append(base / new)
            ratios.append(min(base, new) / values[case, i, 'new', 'pbrs'])
        print(f'{case:16} {median(controls):8.3f} {median(ratios):18.3f} '
              f'{sum(x >= 3 for x in ratios):12}/{len(ratios)}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    parser.add_argument('--long', action='store_true')
    args = parser.parse_args()
    if args.long:
        measure.MODES = {'cpu': 16}
        measure.CASES = {case: n * 5 for case, n in measure.CASES.items()}
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    check_peer_variation(args.file)
