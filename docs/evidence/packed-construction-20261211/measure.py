"""Measure paired generated packed-field consumers and verify a complete capture."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import re
from statistics import median
import subprocess

# Warmup, peer input and validation are identical at N and 2N.
CASES = {
    'set0': 1000000, 'set1': 250000, 'set16': 200000, 'set256': 100000,
    'replace16': 100000, 'rpc8': 100000, 'first16': 100000, 'cached16': 250000,
    'parse16': 150000, 'parse256': 50000, 'read16': 100000, 'read256': 30000,
    'push1': 180000, 'segments8': 60000, 'append16': 50000,
}
VALIDATION = {
    'parse1': 100000, 'parse16': 100000, 'parse256': 100000,
    'ones256': 60000, 'pairs256': 60000, 'mixed16': 80000,
    'mixed256': 20000, 'varied256': 12000, 'wide256': 6000,
    'readparse256': 30000, 'readmixed256': 10000,
    'readvaried256': 8000, 'readwide256': 4000,
}
PEERS = ('pbrs', 'prost')
MODES = {'cpu': 16, 'alloc': 2, 'ir': 2}


def cgroup():
    stat = Path('/sys/fs/cgroup/cpu.stat')
    return dict((k, int(v)) for k, v in map(str.split, stat.read_text().splitlines())) if stat.exists() else {}


def sample(variant, peer, case, mode, block):
    op, size = re.fullmatch(r'([a-z]+)([0-9]+)', case).groups()
    n = CASES[case] if mode == 'cpu' else 2000 if mode == 'alloc' else 500 * (block + 1)
    binary = './' + variant + ('.alloc' if mode == 'alloc' else '.time')
    cmd = [binary, peer, op, size, str(n)]
    if mode == 'ir':
        cmd = ['valgrind', '--quiet', '--tool=callgrind', '--collect-atstart=no',
               '--toggle-collect=packed_window', '--callgrind-out-file=last.ir'] + cmd
    row = subprocess.check_output(cmd, text=True).strip().split(',')
    if len(row) != 4 or bool(row[2]) != (mode == 'alloc'):
        raise ValueError(row)
    if mode == 'ir':
        data = Path('last.ir').read_text()
        total = int(re.search(r'^totals: (\d+)$', data, re.M)[1])
        if total <= 0 or f'summary: {total}\n' not in data or 'packed_window' not in data:
            raise ValueError('incomplete Callgrind window')
        return [n, '', '', '', '', total]
    if mode == 'alloc':
        return [n, '', '', row[2], row[3], '']
    return [n, row[0], row[1], '', '', '']


def capture(path, candidate):
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    variants = ('base', candidate)
    hashes = {p: hashlib.sha256(Path(p).read_bytes()).hexdigest()
              for v in variants for p in (v+'.time', v+'.alloc')}
    before = cgroup()
    with path.open('x', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow('mode block case variant peer iters cpu_ns wall_ns calls bytes ir'.split())
        for mode, blocks in MODES.items():
            print(mode, flush=True)
            for block in range(blocks):
                order = list(CASES)
                random.Random(8261 + block // 2).shuffle(order)
                for i, case in enumerate(order):
                    for peer in PEERS[::1 if (i+block) % 2 else -1]:
                        # Alternate both peer and variant order within each two-block pair.
                        for v in variants[::1 if (PEERS.index(peer)+i+block) % 2 else -1]:
                            values = sample(v, peer, case, mode, block)
                            writer.writerow((mode, block, case, 'new' if v == candidate else 'base', peer, *values))
                f.flush()
    delta = {k: v - before[k] for k, v in cgroup().items()}
    path.with_suffix('.json').write_text(json.dumps(
        dict(cpu=cpu, sha256=hashes, cgroup_delta=delta), indent=2) + '\n')


def report(path):
    data = {}
    opener = gzip.open if path.suffix == '.gz' else open
    with opener(path, 'rt', newline='') as f:
        for row in csv.DictReader(f):
            key = (row['case'], row['peer'], row['variant'], row['mode'], int(row['block']))
            if key in data:
                raise ValueError(f'duplicate {key}')
            data[key] = row
    header = 'case peer cpu(ns) base/new CPU ratio B/N wins wall B/N'
    if 'ir' in MODES:
        header += ' Ir base/new gain(%) calls base/new bytes base/new'
    print(header)
    ratios = {}
    for case in CASES:
        for peer in PEERS:
            def get(variant, mode, field):
                values = []
                for i in range(MODES[mode]):
                    row = data[case, peer, variant, mode, i]
                    n = int(row['iters'])
                    expected = {'cpu': CASES[case], 'alloc': 2000, 'ir': 500*(i+1)}[mode]
                    if n != expected:
                        raise ValueError(row)
                    value = int(row[field])
                    if value < 0 or (value == 0 and mode != 'alloc'):
                        raise ValueError(row)
                    values.append(value)
                if mode == 'cpu':
                    return [v / n for v in values]
                if mode == 'ir':
                    delta = values[1] - values[0]
                    if delta <= 0:
                        raise ValueError(row)
                    return delta / 500
                if values[0] != values[1] or values[0] < 0:
                    raise ValueError(values)
                return values[0] / n
            def both(mode, field):
                return [get(v, mode, field) for v in ('base', 'new')]
            b, c = both('cpu', 'cpu_ns')
            w, x = both('cpu', 'wall_ns')
            ratios[case, peer] = c
            if len(MODES) == 1:
                print(f'{case:14} {peer:5} {median(b):8.2f} {median(c):8.2f} '
                      f'{median(p/q for p,q in zip(b,c)):.4f} {sum(p>q for p,q in zip(b,c))}/{len(b)} '
                      f'{median(p/q for p,q in zip(w,x)):.4f}')
                continue
            ib, ic = both('ir', 'ir')
            calls, sizes = both('alloc', 'calls'), both('alloc', 'bytes')
            print(f'{case:14} {peer:5} {median(b):8.2f} {median(c):8.2f} '
                  f'{median(p/q for p,q in zip(b,c)):.3f} {sum(p>q for p,q in zip(b,c))}/{len(b)} '
                  f'{median(p/q for p,q in zip(w,x)):.3f} {ib:7g} {ic:7g} {100*(1-ic/ib):6.2f} '
                  f'{calls[0]:g}/{calls[1]:g} {sizes[0]:g}/{sizes[1]:g}')
    if len(data) != len(CASES)*len(PEERS)*2*sum(MODES.values()):
        raise ValueError('unexpected cells')
    if 'prost' in PEERS:
        print('case          new-build CPU, median paired Prost/pbrs, pairs at 3x')
        for case in CASES:
            samples = [p/q for p, q in zip(ratios[case, 'prost'], ratios[case, 'pbrs'], strict=True)]
            print(f'{case:14} {median(samples):.3f} {sum(x >= 3 for x in samples)}/{len(samples)}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('trial', choices=('inline', 'owned', 'take', 'mask', 'bounds', 'ten'))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--long', action='store_true', help='recheck longer process and wall windows')
    mode.add_argument('--controls', action='store_true', help='isolate the pbrs parse controls')
    parser.add_argument('--capture', type=Path, help='write a fresh CSV using binaries in the current directory')
    args = parser.parse_args()
    if args.trial in ('mask', 'bounds', 'ten'):
        CASES = VALIDATION
    if args.controls:
        if args.trial != 'ten':
            parser.error('the extra control run is for the final validator')
        PEERS = ('pbrs',)
        MODES = {'cpu': 32}
        CASES = {k: CASES[k]*8 for k in ('parse1', 'parse16', 'parse256', 'ones256', 'pairs256')}
    if args.long:
        if args.trial not in ('owned', 'take', 'bounds', 'ten'):
            parser.error('no long control for that trial')
        MODES = {'cpu': 16}
        if CASES is VALIDATION:
            CASES = {key: n*5 for key, n in CASES.items()}
        else:
            PEERS = ('pbrs',)
            CASES = {key: CASES[key]*10 for key in
                     ('set16', 'parse16', 'parse256', 'read16', 'read256', 'cached16', 'append16')}
    if args.capture:
        path = args.capture
        if path.suffix != '.csv' or path.with_suffix('.json').exists():
            parser.error('use a fresh .csv file and metadata path')
        capture(path, args.trial)
    else:
        if args.trial == 'inline':
            # The initial pilot kept a fixed variant order per peer. Fresh
            # runs always use the balanced schedule, including this variant.
            MODES['cpu'] = 8
        stem = args.trial + ('-long' if args.long else '-controls' if args.controls else '')
        path = Path(__file__).parent / 'samples' / (stem + '.csv.gz')
    report(path)
