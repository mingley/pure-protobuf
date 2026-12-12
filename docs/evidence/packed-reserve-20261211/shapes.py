"""Measure full reads of mixed packed IDs, optionally followed by one push."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packed-wide-reads-20261211'))
from measure_reads import compare_peers, measure


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--controls', action='store_true', help='repeat cached and negative ID controls')
    mode.add_argument('--boundary', action='store_true', help='repeat the controls outside 81–160 bytes')
    mode.add_argument('--append', action='store_true', help='use the read-and-push binary')
    args = parser.parse_args()
    prefix = 'append' if args.append else 'read'
    measure.CASES = {
        prefix + order + str(n): 24000
        for order in ('front', 'middle', 'rear', 'alternating')
        for n in (16, 17, 23)
    }
    if args.append:
        measure.CASES.update({
            prefix + key: 24000
            for key in ('negative9', 'negative15', 'negative16', 'large16', 'ones81', 'pairs41')
        })
    if args.controls:
        measure.MODES = {'cpu': 16}
        measure.CASES = {
            'negative256': 36000, 'readnegative256': 12000, 'cachedlarge256': 640000,
        }
    if args.boundary:
        measure.MODES = {'cpu': 16}
        measure.CASES = {
            'readnegative8': 144000, 'readnegative17': 112000,
            'readones80': 128000, 'readpairs40': 128000,
        }
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        measure.capture(args.file, args.capture)
    measure.report(args.file)
    compare_peers(args.file)
