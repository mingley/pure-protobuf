"""Compare two separately linked pbrs consumers of the same negative IDs."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess

CASES = {'negative256': 36000, 'readnegative256': 16000}
BLOCKS = 16


def counters():
    stat = Path('/sys/fs/cgroup/cpu.stat')
    return dict((k, int(v)) for k, v in map(str.split, stat.read_text().splitlines()))


def capture(path, trial):
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    binaries = {'base': 'base.negative', 'new': trial + '.negative'}
    hashes = {p: hashlib.sha256(Path(p).read_bytes()).hexdigest() for p in binaries.values()}
    before = counters()
    with path.open('x', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow('case block variant iters cpu_ns wall_ns'.split())
        for block in range(BLOCKS):
            for i, (case, n) in enumerate(CASES.items()):
                for variant in list(binaries)[::1 if (block + i) % 2 else -1]:
                    cmd = ['./' + binaries[variant], case, str(n)]
                    cpu_ns, wall_ns, _, _ = subprocess.check_output(cmd, text=True).strip().split(',')
                    writer.writerow((case, block, variant, n, cpu_ns, wall_ns))
    delta = {k: v - before[k] for k, v in counters().items()}
    path.with_suffix('.json').write_text(json.dumps(
        dict(cpu=cpu, sha256=hashes, cgroup_delta=delta), indent=2) + '\n')


def report(path):
    times = {}
    opener = gzip.open if path.suffix == '.gz' else open
    with opener(path, 'rt', newline='') as data:
        for row in csv.DictReader(data):
            case = row['case']
            key = case, int(row['block']), row['variant']
            n = int(row['iters'])
            values = [int(row[k]) / n for k in ('cpu_ns', 'wall_ns')]
            if key in times or n != CASES[case] or min(values) <= 0:
                raise ValueError(row)
            times[key] = values
    if len(times) != len(CASES) * BLOCKS * 2:
        raise ValueError('incomplete paired data')
    print('case            metric   base ns  trial ns   ratio  wins')
    for case in CASES:
        for i, metric in enumerate(('cpu', 'wall')):
            a, b = [[times[case, j, v][i] for j in range(BLOCKS)] for v in ('base', 'new')]
            ratios = [x / y for x, y in zip(a, b)]
            print(f'{case:16} {metric:4} {median(a):9.2f} {median(b):9.2f} '
                  f'{median(ratios):7.4f} {sum(r > 1 for r in ratios):3}/{BLOCKS}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='BINARY_PREFIX')
    args = parser.parse_args()
    if args.capture:
        if args.file.suffix != '.csv' or args.file.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        capture(args.file, args.capture)
    report(args.file)
