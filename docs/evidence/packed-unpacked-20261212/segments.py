"""Compare equal generated ID sequences split into packed and unpacked runs."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-wide-reads-20261211'))
from measure_reads import compare_peers, measure


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    parser.add_argument('--long', action='store_true')
    args = parser.parse_args()
    measure.CASES = {
        op + layout + str(n): 20000 if n == 16 else 4000
        for op in ('parse', 'read', 'append')
        for layout in ('single', 'mixed', 'pair', 'unpacked')
        for n in (16, 256)
    }
    if args.long:
        measure.MODES = {'cpu': 16}
        measure.CASES = {k: 4 * v for k, v in measure.CASES.items()}
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    compare_peers(args.file)
