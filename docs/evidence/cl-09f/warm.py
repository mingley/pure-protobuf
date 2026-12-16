"""CL-09e follow-up. Keep the server fixed and rotate all four client positions."""
import argparse
import gzip
import json
import math
import os
from pathlib import Path
from runpy import run_path
import shlex
from statistics import median
import tempfile

HERE = Path(__file__).resolve().parent
PRIOR = Path('docs/evidence/cl-09e')
LIB = run_path(str(PRIOR/'compare.py'))
SMOKE = LIB['SMOKE']
check, fingerprint, cpu = LIB['check'], LIB['fingerprint'], LIB['CPU_STAT']
WARMUP = 256
COUNT = 32768
ARMS = ('before', 'repeat', 'after', 'tonic')
# Williams square. Each arm takes every position and follows every other arm once.
ORDERS = ((0, 1, 3, 2), (1, 2, 0, 3), (2, 3, 1, 0), (3, 0, 2, 1))


def schedule(pilot):
    orders = ORDERS[:1] if pilot else (*ORDERS, *reversed(ORDERS), *ORDERS[2:], *ORDERS[:2])
    for block, order in enumerate(orders):
        for secure in ([False, True] if block % 2 else [True, False]):
            for arm in order:
                yield block, 1024 if pilot else COUNT, 'tls' if secure else 'unary', ARMS[arm]


def cell(job):
    c = LIB['cell'](job)
    if job[-1] == 'tonic':
        c['pair'][0] = 'tonic'
    return c


def pin(folder, role, exe, core):
    script = folder/role
    extra = f' --warmup-rpcs={WARMUP}' if role == 'client' else ''
    script.write_text(f'#!/bin/sh\nexec taskset -c {core} {shlex.quote(str(exe))} "$@"{extra}\n')
    script.chmod(0o700)
    return script


def measure(job, bins, source):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        server = pin(folder, 'server', bins['before'], 0)
        client = pin(folder, 'client', bins['after' if job[-1] == 'after' else 'before'], 2)
        args = argparse.Namespace(binary=client, source_checkout=source, rpc_count=job[1], duration=30)
        result = SMOKE['run_cell'](args, cell(job), folder/'logs', server_binary=server)
        if not result.get('passed'):
            raise ValueError((result.get('error'), (folder/'logs/client.stderr').read_text()[-1000:]))
        row = {k: result[k] for k in ('cell', 'environment', 'metrics')}
        row['job'] = job
        row['hz'] = os.sysconf('SC_CLK_TCK')
        last = result['resource_samples'][-1]
        for side in ('client', 'server'):
            start = result['server_cpu_before'] if side == 'server' else {}
            row[side] = [last[side][key]-start.get(key, 0) for key in ('user_ticks', 'system_ticks')]
        return row


def validate(row, job):
    check(tuple(row['job']) == job and row['cell'] == cell(job), 'schedule or endpoint')
    check(row['environment'] == {'TOKIO_WORKER_THREADS': '2'}, 'workers')
    n, m = job[1], row['metrics']
    SMOKE['validate_metrics'](m)
    check(m['attempted_rpcs'] == m['successful_rpcs'] == n and
          m.get('warmup_successful_rpcs') == WARMUP, 'RPC count')
    check(m['payload_request_bytes'] == m['payload_response_bytes'] == 1024
          and m['payload_pattern'] == 'zero' and m['payload_validation'] == 'length-only', 'payload')
    check(m['duration_nanos'] > 0 and
          math.isclose(m['throughput_qps'], 1e9*n/m['duration_nanos'], rel_tol=1e-5), 'throughput')
    for k in ('service_latency_nanos', 'e2e_latency_nanos'):
        hist = m[k]['histogram']
        check(hist['total_count'] == sum(b['count'] for b in hist['buckets']) == n, 'latency count')
        check(0 < m[k]['p50_nanos'] <= m[k]['p99_nanos'], 'latency range')
    for side in ('client', 'server'):
        check(len(row[side]) == 2 and all(type(t) is int and t >= 0 for t in row[side])
              and sum(row[side]) and row['hz'] > 0, 'CPU')


def capture(path, binaries, source, pilot):
    bins = dict(zip(('before', 'after'), (p.resolve() for p in binaries), strict=True))
    ids = {k: fingerprint(p) for k, p in bins.items()}
    check(len(set(ids.values())) == 2, 'same binary')
    check({0, 2} <= set(os.sched_getaffinity(0)), 'endpoint CPUs')
    doc = dict(source=LIB['PIN'], patch=LIB['patch_digest'](), binaries=ids, pilot=pilot,
               server_cpu=0, client_cpu=2, start=cpu(), rows=[])
    for job in schedule(pilot):
        row = measure(job, bins, source.resolve())
        validate(row, job)
        doc['rows'].append(row)
        print(*job, round(row['metrics']['throughput_qps']), flush=True)
    doc['end'] = cpu()
    check(ids == {k: fingerprint(p) for k, p in bins.items()}, 'binary changed')
    with path.open('xb') as f:
        f.write(gzip.compress(json.dumps(doc, separators=(',', ':')).encode(), mtime=0))


def values(r):
    m = r['metrics']
    return (m['throughput_qps'], m['e2e_latency_nanos']['p99_nanos']/1000,
            *(1e6*sum(r[side])/r['hz']/(WARMUP+r['job'][1]) for side in ('client', 'server')))


def report(path):
    d = json.loads(gzip.decompress(path.read_bytes()))
    check(d['source'] == LIB['PIN'] and d['patch'] == LIB['patch_digest']()
          and (d['server_cpu'], d['client_cpu']) == (0, 2), 'sources or placement')
    check(set(d['binaries']) == {'before', 'after'} and len(set(d['binaries'].values())) == 2, 'binaries')
    if path == HERE/'warm.json.gz':
        original = json.loads(gzip.decompress((PRIOR/'timing.json.gz').read_bytes()))
        check(d['binaries'] == original['binaries'] and d['pilot'] is False, 'archived binaries')
    groups = {}
    for row, job in zip(d['rows'], schedule(d['pilot']), strict=True):
        validate(row, job)
        i, n, name, arm = job
        groups.setdefault(name, {}).setdefault(i, {})[arm] = values(row)
    print(len(d['rows']), 'cells,', len(d['rows'])*n, 'measured,', len(d['rows'])*WARMUP,
          'warmups,', d['end']['nr_throttled']-d['start']['nr_throttled'], 'throttles')
    for case, blocks in groups.items():
        for k, label in enumerate(('rpc/s', 'p99 us', 'client us', 'server us')):
            a, b, c, t = [[row[arm][k] for row in blocks.values()] for arm in ARMS]
            base = [(x+y)/2 for x,y in zip(a, b, strict=True)]
            print(case, label, 'base/new/tonic', *(round(median(r), 3) for r in [base, c, t]),
                  'A/A abs', round(median(abs(x/y-1) for x,y in zip(a, b, strict=True)), 3))
            for key, ref in [('base', base), ('tonic', t)]:
                ratios = [x/y if k else y/x for x,y in zip(ref, c, strict=True)]
                print(key, round(median(ratios), 3), 'wins', sum(r>1 for r in ratios),
                      [round(r, 3) for r in ratios])


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--capture', nargs=2, type=Path, metavar=('BEFORE', 'AFTER'))
    parser.add_argument('--data', type=Path, default=HERE/'warm.json.gz')
    parser.add_argument('--source', type=Path, default=Path.cwd())
    parser.add_argument('--pilot', action='store_true')
    args = parser.parse_args()
    if args.capture:
        capture(args.data, args.capture, args.source, args.pilot)
    report(args.data)
