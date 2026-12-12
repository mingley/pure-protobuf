"""Sample components separately from the public generated parser."""
import argparse
import csv
import gzip
import hashlib
import json
import os
import random
import subprocess
from pathlib import Path
from statistics import median


def stat():
    return {k: int(v) for k, v in (row.split() for row in
            Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines())}


COUNTS = dict(validate=10000, message=60000, payload=60000, parse=9000, prost=3200)
CASES = [(layout, offset, op) for layout in ('blend', 'shift', 'group', 'scatter')
         for offset in (0, 3, 15, 31, 63) for op in COUNTS]
BLOCKS = 12


def capture(path, trial):
    cpus = os.sched_getaffinity(0)
    if len(cpus) != 1:
        raise ValueError('select a single CPU with taskset')
    rng = random.Random(2009)
    binaries = ['main', trial]
    if trial == 'main':
        raise ValueError('supply the second binary')
    meta = path.with_suffix('').with_suffix('.json')
    if meta.exists():
        raise ValueError('use a new output path')
    hashes = {file: hashlib.sha256(Path(file).read_bytes()).hexdigest() for file in binaries}
    before = stat()
    with gzip.open(path, 'xt', newline='') as handle:
        out = csv.writer(handle)
        out.writerow(['layout', 'offset', 'op', 'block', 'binary', 'iterations', 'cpu', 'wall'])
        for block in range(BLOCKS):
            for layout, offset, op in rng.sample(CASES, len(CASES)):
                iters = COUNTS[op]
                for binary in binaries[::1 if block % 2 else -1]:
                    line = subprocess.check_output(
                        ['./' + binary, op, layout, str(offset), str(iters)], text=True)
                    cpu, wall, _, _ = line.strip().split(',')
                    out.writerow([layout, offset, op, block, binary, iters, cpu, wall])
    diff = {k: value - before[k] for k, value in stat().items()}
    meta.write_text(json.dumps(dict(cpu=cpus.pop(), sha256=hashes, cgroup_delta=diff), indent=2) + '\n')


def report(path):
    data = {}
    with gzip.open(path, 'rt', newline='') as handle:
        for row in csv.DictReader(handle):
            key = (row['layout'], int(row['offset']), row['op'], int(row['block']), row['binary'])
            if key in data or int(row['iterations']) != COUNTS[key[2]]:
                raise ValueError(key)
            data[key] = [int(row[clock]) / COUNTS[key[2]] for clock in ('cpu', 'wall')]
    names = {key[-1] for key in data}
    names.remove('main')
    trial, = names
    if len(data) != len(CASES) * 2 * BLOCKS:
        raise ValueError('incomplete capture')
    print(f'layout offset operation main {trial} CPU-ratio wall-ratio CPU-wins')
    for case in CASES:
        pairs = [(data[*case, i, 'main'], data[*case, i, trial]) for i in range(BLOCKS)]
        times = [median(pair[j][0] for pair in pairs) for j in (0, 1)]
        ratios = [median(a[j] / b[j] for a, b in pairs) for j in (0, 1)]
        print(*case, *(round(n, 2) for n in times), *(round(n, 4) for n in ratios),
              sum(a[0] > b[0] for a, b in pairs))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--capture', metavar='TRIAL_BINARY')
    args = parser.parse_args()
    if args.capture:
        capture(args.file, args.capture)
    report(args.file)
