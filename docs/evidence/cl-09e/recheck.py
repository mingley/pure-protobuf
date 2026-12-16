"""Reverse client order with one logical CPU per endpoint. Repeat heap totals separately."""
import argparse
import gzip
import itertools
import json
import os
from pathlib import Path
import shlex
from statistics import median
import tempfile

from compare import CASES, CPU_STAT, HERE, PIN, check, fingerprint, run, validate


def plan(profile):
    sizes = list(CASES) if not profile else ['unary', 'four', 'pool']
    orders = list(itertools.permutations(('before', 'repeat', 'after'))) if not profile else [
        ('before', 'after'), ('after', 'before'), ('after', 'before'), ('before', 'after')]
    for i, order in enumerate(orders):
        for case in sizes:
            for arm in order:
                yield i, 2048 if profile else 4096, case, arm


def pin(folder, name, core, binary):
    path = folder/name
    path.write_text(f'#!/bin/sh\nexec taskset -c {core} {shlex.quote(str(binary))} "$@"\n')
    path.chmod(0o700)
    return path


def capture(before, after, source, profile, path):
    bins = dict(before=before, repeat=before, after=after)
    ids = {key: fingerprint(binary) for key, binary in bins.items() if key != 'repeat'}
    data = dict(source=PIN, binaries=ids, rows=[], profile=profile, start=CPU_STAT(),
                cpus=sorted(os.sched_getaffinity(0)))
    for job in plan(profile):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            if profile:
                row = run(job, bins, source, profile, folder)
            else:
                server = pin(folder, 'server', 0, before)
                client = pin(folder, 'client', 2, bins[job[-1]])
                row = run(job, {job[-1]: client}, source, profile, folder, server=server)
        validate(row, job, profile)
        data['rows'].append(row)
        print(job, flush=True)
    data['end'] = CPU_STAT()
    check(ids == {'before': fingerprint(before), 'after': fingerprint(after)}, 'binary changed')
    with path.open('xb') as f:
        f.write(gzip.compress(json.dumps(data, separators=(',', ':')).encode(), mtime=0))


def report(path, profile, reference):
    data = json.loads(gzip.decompress(path.read_bytes()))
    check(data['source'] == PIN and data['binaries'] == reference and data['profile'] == profile, 'build')
    check({0, 2}.issubset(data['cpus']), 'cpu placement')
    rows = {}
    for job, row in zip(plan(profile), data['rows'], strict=True):
        validate(row, job, profile)
        block, n, case, arm = job
        rows.setdefault(case, {}).setdefault(block, {})[arm] = row
    print(n*len(data['rows']), 'calls,', data['end']['nr_throttled']-data['start']['nr_throttled'], 'throttles')
    for case, blocks in rows.items():
        if profile:
            for key in ('allocs', 'bytes', 'map_allocs'):
                a, b = [[block[arm]['profile'][key]/n for block in blocks.values()] for arm in ('before', 'after')]
                print(case, key, round(median(a), 3), round(median(b), 3),
                      'changes', [round(y-x, 3) for x, y in zip(a, b, strict=True)])
            continue
        for key, value in [('rate', lambda r: r['metrics']['throughput_qps']),
                           ('p99', lambda r: r['metrics']['e2e_latency_nanos']['p99_nanos']/1000)]:
            a, same, b = [[value(block[arm]) for block in blocks.values()] for arm in ('before', 'repeat', 'after')]
            base = [(x+y)/2 for x, y in zip(a, same, strict=True)]
            ratios = [v/u if key == 'rate' else u/v for u, v in zip(base, b, strict=True)]
            print(case, key, round(median(base), 2), round(median(b), 2), round(median(ratios), 3),
                  'A/A median absolute change', round(median(abs(x/y-1) for x,y in zip(a,same,strict=True)), 3),
                  [round(r,3) for r in ratios])


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--capture', type=Path, nargs=2)
    parser.add_argument('--source', type=Path, default=Path.cwd())
    parser.add_argument('--dir', type=Path, default=HERE)
    args = parser.parse_args()
    ids = json.loads(gzip.decompress((args.dir/'timing.json.gz').read_bytes()))['binaries']
    for mode in (None, 'heap'):
        file = args.dir/('long-heap.json.gz' if mode else 'separate.json.gz')
        if args.capture:
            capture(*(b.resolve() for b in args.capture), args.source.resolve(), mode, file)
        report(file, mode, ids)
