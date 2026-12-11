"""Run the generated full-read comparison across the reservation boundary."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-wide-reads-20261211'))
from measure_reads import compare_peers, measure


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    args = parser.parse_args()
    measure.CASES = {
        'readnegative8': 36000, 'readnegative9': 36000, 'readnegative12': 32000,
        'readnegative15': 28000, 'readnegative16': 112000, 'readnegative17': 28000,
        'readlarge12': 28000, 'readlarge16': 88000,
        'readones80': 32000, 'readones81': 32000, 'readones128': 32000,
        'readpairs40': 32000, 'readpairs41': 32000, 'readpairs64': 32000,
    }
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    compare_peers(args.file)
