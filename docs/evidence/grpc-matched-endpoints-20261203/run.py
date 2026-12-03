#!/usr/bin/env python3
"""Run the December 3 matched-Prost transport screen with the source-pinned harness."""

import argparse
import itertools
import json
import os
import platform
import runpy
from pathlib import Path
from types import SimpleNamespace


SOURCE_REV = 'bc4f20bc9f31e64478f8383adec60897328fe3db'
CANDIDATE = '65e44a4872940dbf874f1c88cdbebe3e385cb036'
DRIVER = Path(__file__).resolve().parents[3]
PAIRS = [('native', 'native'), ('native', 'tonic'), ('tonic', 'native'), ('tonic', 'tonic')]
# Each pairing occurs once in each position and follows every other pairing once.
ORDERS = [(0, 1, 3, 2), (1, 2, 0, 3), (2, 3, 1, 0), (3, 0, 2, 1)]


def cpu_stat():
    path = Path('/sys/fs/cgroup/cpu.stat')
    return {k: int(v) for k, v in (line.split() for line in path.read_text().splitlines())}


def endpoint_runs(alloc, binary):
    orders = ORDERS[:2] if alloc else ORDERS
    for block, order in enumerate(orders):
        shapes = ('unary', 'server_stream') if block % 2 == 0 else ('server_stream', 'unary')
        for shape in shapes:
            for index in order:
                client, server = PAIRS[index]
                counts = (1024, 2048) if block == 0 else (2048, 1024)
                for count in counts if alloc else (16384,):
                    yield block, shape, 4, client, server, None, binary, count


def server_runs(alloc, baseline, candidate):
    servers = [('baseline', 'native', baseline), ('candidate', 'native', candidate), ('tonic', 'tonic', baseline)]
    orders = list(itertools.permutations(servers))
    if alloc:
        orders = [orders[0], orders[-1]]
    shapes = [('unary', 1), ('server_stream', 4), ('server_stream', 128)]
    for block, order in enumerate(orders):
        offset = block % len(shapes)
        for shape, messages in shapes[offset:] + shapes[:offset]:
            for role, transport, binary in order:
                n = 256 if messages == 128 else 1024
                counts = (n, 2 * n) if block % 2 == 0 else (2 * n, n)
                for count in counts if alloc else (16 * n,):
                    yield block, shape, messages, 'native', transport, role, binary, count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['timing', 'allocations'])
    parser.add_argument('source', type=Path, help='clean worktree at the recorded revision')
    parser.add_argument('build', type=Path, help='directory from build-rpc-bench.py')
    parser.add_argument('output', type=Path, help='new directory outside tracked source')
    parser.add_argument('--compare-server', type=Path, nargs=2, metavar=('CANDIDATE_SOURCE', 'CANDIDATE_BUILD'),
                        help='compare only the server binary while holding the baseline native client fixed')
    args = parser.parse_args()
    source, build, output = (p.resolve() for p in (args.source, args.build, args.output))
    driver = DRIVER if args.compare_server else source
    smoke = runpy.run_path(str(driver / 'scripts/grpc-load-smoke.py'))
    alloc = args.mode == 'allocations'
    binary = build / 'rpc-bench'
    built = smoke['verified_build'](build / 'build.json', binary, source,
                                    require_allocation_counts=alloc)
    if built['source']['commit'] != SOURCE_REV or built['allocation_counts'] != alloc:
        raise ValueError('incorrect source revision or allocator mode')
    output.mkdir(parents=True, exist_ok=False)
    rows = []
    result = {
        'mode': args.mode, 'source': built['source'], 'binary_sha256': built['binary_sha256'],
        'cargo_command': built['command'], 'tools': built['tools'], 'kernel': platform.release(),
        'cpu_model': next(line.split(':', 1)[1].strip() for line in Path('/proc/cpuinfo').read_text().splitlines()
                          if line.startswith('model name')),
        'affinity': sorted(os.sched_getaffinity(0)), 'clock_ticks_per_second': os.sysconf('SC_CLK_TCK'),
        'cpu_quota_period': Path('/sys/fs/cgroup/cpu.max').read_text().strip(),
        'cgroup_start': cpu_stat(), 'cells': rows,
    }
    options = SimpleNamespace(binary=binary, duration=15, allocation_counts=alloc, source_checkout=source)
    if args.compare_server:
        candidate_source, candidate_build = (p.resolve() for p in args.compare_server)
        candidate_binary = candidate_build / 'rpc-bench'
        candidate = smoke['verified_build'](candidate_build / 'build.json', candidate_binary, candidate_source,
                                             require_allocation_counts=alloc)
        if candidate['source']['commit'] != CANDIDATE or candidate['allocation_counts'] != alloc:
            raise ValueError('incorrect candidate source revision or allocator mode')
        if candidate['tools'] != built['tools'] or candidate['source']['locks'] != built['source']['locks']:
            raise ValueError('candidate toolchain or dependency locks differ')
        result['candidate'] = {'source': candidate['source'], 'binary_sha256': candidate['binary_sha256']}
        runs = server_runs(alloc, binary, candidate_binary)
    else:
        runs = endpoint_runs(alloc, binary)
    for block, shape, messages, client, server, role, server_binary, count in runs:
        cell = dict(pair=(client, 'prost', server, 'prost'), shape=shape, payload_bytes=1024,
                    tls=False, compression='identity', connections=1, in_flight=8, repeat=block)
        options.rpc_count = count
        directory = output / f'cell-{len(rows):03d}'
        if args.compare_server:
            cell['stream_messages'] = messages
            report = smoke['run_cell'](options, cell, directory, server_binary=server_binary)
        else:
            report = smoke['run_cell'](options, cell, directory)
        if not report['passed']:
            raise RuntimeError(f"{directory}: {report.get('error')}")
        metrics = report['metrics']
        row = dict(block=block + 1, client=client, server=server, shape=shape,
                   rpc_count=metrics['successful_rpcs'])
        if args.compare_server:
            row.update(server_build=role, messages=messages)
        if alloc:
            row['allocations'] = {side: {k: totals[k] for k in ('allocations', 'requested_bytes')}
                                  for side, totals in report['allocation_totals'].items()}
        else:
            row.update(qps=metrics['throughput_qps'], duration_ns=metrics['duration_nanos'],
                       p50_ns=metrics['e2e_latency_nanos']['p50_nanos'],
                       p99_ns=metrics['e2e_latency_nanos']['p99_nanos'],
                       client_cpu_s=report['client_lifetime_cpu_seconds'],
                       server_cpu_s=report['server_cpu_during_client_seconds'])
        rows.append(row)
    result['cgroup_end'] = cpu_stat()
    (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    print(f"{len(rows)} successful cells in {output}")


if __name__ == '__main__':
    main()
