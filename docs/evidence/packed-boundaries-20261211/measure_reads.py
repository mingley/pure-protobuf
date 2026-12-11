"""Measure generated packed reads and parse/drop controls against the same Prost build."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-decode-20261211'))
from compare import check_peer_variation, measure


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    parser.add_argument('--long', action='store_true')
    args = parser.parse_args()

    # Parse/drop and parse + sum are separate workloads for both implementations.
    measure.CASES = {
        'parse1': 90000, 'parse16': 80000, 'parse256': 25000,
        'ones256': 25000, 'pairs256': 20000, 'negative256': 9000,
        'mixed256': 16000, 'varied256': 10000, 'blend256': 9000,
        'readnegative1': 70000, 'readnegative16': 28000, 'readnegative256': 4000,
        'readparse256': 25000, 'readones256': 25000, 'readpairs256': 20000,
        'readmixed256': 10000, 'readvaried256': 8000, 'readblend256': 6500,
    }
    for width in ('five', 'six', 'seven', 'eight', 'nine'):
        measure.CASES[width + '256'] = 5000
        measure.CASES['read' + width + '256'] = 3000
    if args.long:
        measure.MODES = {'cpu': 16}
        measure.CASES = {case: n * 4 for case, n in measure.CASES.items()}
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    check_peer_variation(args.file)


if __name__ == '__main__':
    main()
