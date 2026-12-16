"""Hold the server binary and Prost codec fixed. Measure the client separately."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
from runpy import run_path
import shlex
from statistics import median
import tempfile

HERE = Path(__file__).resolve().parent
PIN = '5dda141618931513edd161b4017a2841d847e750'
SMOKE = run_path('scripts/grpc-load-smoke.py')
CPU_STAT = run_path('docs/evidence/rx-10f/delivery.py')['MATRIX']['cpu_stat']
CASES = {
    'serial': ('unary', False, 1, 1),
    'unary': ('unary', False, 1, 8),
    'four': ('server_stream', False, 1, 8),
    'tls': ('unary', True, 1, 8),
    'pool': ('unary', False, 16, 128),
}


def check(ok, msg):
    if not ok:
        raise ValueError(msg)


def fingerprint(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def patch_digest():
    return hashlib.sha256(gzip.decompress((HERE / 'cache.patch.gz').read_bytes())).hexdigest()


def plan(profile):
    sizes = [128, 1024] if profile else [8192] * 4
    for block, count in enumerate(sizes):
        for index, name in enumerate(CASES):
            order = ['before', 'after']
            if (block + index) % 2:
                order.reverse()
            for arm in order:
                yield block, count, name, arm


def cell(job):
    block, _, name, _ = job
    shape, tls, conns, inflight = CASES[name]
    return dict(pair=['native', 'prost', 'tonic', 'prost'], compression='identity', shape=shape,
                payload_bytes=1024, connections=conns, in_flight=inflight, tls=tls,
                stream_messages=4, repeat=block)


def read_profile(raw):
    doc = json.loads(raw)
    check(doc['mode'] == 'heap' and doc['pps'], 'missing heap points')
    blocks = requested = clones = clone_bytes = 0
    for point in doc['pps']:
        blocks += point['tbk']
        requested += point['tb']
        names = [doc['ftbl'][i] for i in point['fs']]
        if any('HeaderMap as core::clone::Clone>::clone' in n for n in names) and any(
                'grpc_request_miss' in n or 'cached_stock_post' in n for n in names):
            clones += point['tbk']
            clone_bytes += point['tb']
    return dict(allocs=blocks, bytes=requested, map_allocs=clones, map_bytes=clone_bytes,
                sha256=hashlib.sha256(raw).hexdigest())


def run(job, bins, source, profile, root, server=None):
    _, count, _, arm = job
    binary = bins[arm]
    if profile:
        wrapper = root/'driver'
        options = ('--tool=dhat --num-callers=20 --dhat-out-file=' + shlex.quote(str(root/'heap.json'))
                   if profile == 'heap' else '--tool=callgrind --callgrind-out-file=' + shlex.quote(str(root/'cg')))
        wrapper.write_text('#!/bin/sh\nexec valgrind --quiet ' + options + ' ' + shlex.quote(str(binary)) + ' "$@"\n')
        wrapper.chmod(0o700)
        binary = wrapper
    options = argparse.Namespace(binary=binary, source_checkout=source, rpc_count=count, duration=30)
    result = SMOKE['run_cell'](options, cell(job), root/'logs', server_binary=server or bins['before'])
    if not result.get('passed'):
        print((root/'logs'/'client.stderr').read_text()[-1200:])
        raise ValueError(result.get('error', 'endpoint failed'))
    row = {k: result[k] for k in ('cell', 'environment', 'metrics')}
    last = result['resource_samples'][-1]['client']
    row['ticks'] = [last['user_ticks'], last['system_ticks'], os.sysconf('SC_CLK_TCK')]
    if profile == 'heap':
        row['profile'] = read_profile((root/'heap.json').read_bytes())
    if profile == 'instructions':
        row['profile'] = dict(instructions=SMOKE['callgrind_instructions'](root/'cg'), sha256=fingerprint(root/'cg'))
    row['job'] = job
    return row


def validate(row, job, profile):
    check(tuple(row['job']) == job and row['cell'] == cell(job), 'wrong workload')
    check(row['environment'] == {'TOKIO_WORKER_THREADS': '2'}, 'workers')
    m = row['metrics']
    SMOKE['validate_metrics'](m)
    check(m['attempted_rpcs'] == m['successful_rpcs'] == job[1], 'call count')
    check(len(row['ticks']) == 3 and all(type(n) is int and n >= 0 for n in row['ticks'])
          and row['ticks'][2] and sum(row['ticks'][:2]), 'process CPU counters')
    check(('profile' in row) == bool(profile), 'mixed passes')
    if profile == 'instructions':
        check(row['profile']['instructions'] > 0, 'empty profile')
    if profile == 'heap':
        p = row['profile']
        check(p['allocs'] >= p['map_allocs'] >= 0 and p['bytes'] >= p['map_bytes'] >= 0, 'heap totals')


def capture(files, source, profile, destination):
    bins = dict(zip(('before', 'after'), [path.resolve() for path in files], strict=True))
    digests = {k: fingerprint(b) for k, b in bins.items()}
    check(digests['before'] != digests['after'], 'identical binaries')
    data = dict(source=PIN, binaries=digests, patch=patch_digest(),
                cpus=sorted(os.sched_getaffinity(0)), profile=profile, start=CPU_STAT(), rows=[])
    for job in plan(profile):
        with tempfile.TemporaryDirectory() as folder:
            row = run(job, bins, source.resolve(), profile, Path(folder))
        validate(row, job, profile)
        print(job, row.get('profile', row['metrics']['e2e_latency_nanos']['p99_nanos']), flush=True)
        data['rows'].append(row)
    data['end'] = CPU_STAT()
    check(digests == {k: fingerprint(b) for k, b in bins.items()}, 'binaries changed')
    with destination.open('xb') as f:
        f.write(gzip.compress(json.dumps(data, separators=(',', ':')).encode(), mtime=0))


def report(path, profile):
    data = json.loads(gzip.decompress(path.read_bytes()))
    check(data['source'] == PIN and data['profile'] == profile and data['patch'] == patch_digest()
          and data['binaries']['before'] != data['binaries']['after'], 'capture mismatch')
    groups = {name: {'before': [], 'after': []} for name in CASES}
    for row, job in zip(data['rows'], plan(profile), strict=True):
        validate(row, job, profile)
        u, s, hz = row['ticks']
        metrics = dict(row['metrics'], lifetime_cpu=(u + s) / hz)
        groups[job[2]][job[3]].append(row['profile'] if profile else metrics)
    throttles = data['end']['nr_throttled'] - data['start']['nr_throttled']
    print(profile or 'timing', sum(x['job'][1] for x in data['rows']), 'calls,', throttles, 'throttles')
    for case, group in groups.items():
        before, after = group['before'], group['after']
        if profile:
            fields = ('instructions',) if profile == 'instructions' else ('allocs', 'bytes', 'map_allocs', 'map_bytes')
            for field in fields:
                values = [(runs[1][field] - runs[0][field]) / (1024 - 128) for runs in (before, after)]
                print(case, field, *[round(v, 3) for v in values])
        else:
            for label, get in [('rate', lambda x: x['throughput_qps']),
                               ('p99', lambda x: x['e2e_latency_nanos']['p99_nanos'] / 1000),
                               ('client CPU', lambda x: x['lifetime_cpu'] * 1e6 / x['successful_rpcs'])]:
                a, b = [[get(m) for m in rows] for rows in (before, after)]
                ratios = [y/x if label == 'rate' else x/y for x,y in zip(a,b,strict=True)]
                print(case, label, round(median(a),2), round(median(b),2), round(median(ratios),3),
                      [round(r,3) for r in ratios])
    return data['binaries']


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--capture', type=Path, nargs=2, metavar=('BEFORE', 'AFTER'))
    parser.add_argument('--source', type=Path, default=Path.cwd())
    parser.add_argument('--dir', type=Path, default=HERE)
    args = parser.parse_args()
    ids = []
    for mode in (None, 'heap', 'instructions'):
        file = args.dir/((mode or 'timing') + '.json.gz')
        if args.capture:
            capture(args.capture, args.source, mode, file)
        ids.append(report(file, mode))
    check(ids[0] == ids[1] == ids[2], 'different binaries')
