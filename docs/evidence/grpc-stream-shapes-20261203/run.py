#!/usr/bin/env python3
"""Compare native and Tonic servers at a fixed response payload per stream."""

import argparse
import hashlib
import itertools
import json
import os
import platform
import runpy
import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[3]
SOURCE = '65e44a4872940dbf874f1c88cdbebe3e385cb036'
MODES = ('timing', 'counts', 'syscalls')
# Socket writes are a subset of these process-wide operations.
WRITES = ('write', 'writev', 'sendto', 'sendmsg', 'sendmmsg')


def cpu_stat():
    return {k: int(v) for k, v in (line.split() for line in
            Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines())}


def schedule(mode):
    for block, shapes in enumerate(itertools.permutations((1, 4, 16))):
        if mode != 'timing' and block >= 2:
            break
        for messages in shapes:
            servers = ('native', 'tonic') if block % 2 else ('tonic', 'native')
            n = 128 if mode == 'syscalls' else 1024
            counts = (n, 2*n) if block % 2 == 0 else (2*n, n)
            for server in servers:
                for count in ((16384,) if mode == 'timing' else counts):
                    yield block + 1, messages, server, count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=MODES)
    parser.add_argument('source', type=Path)
    parser.add_argument('build', type=Path)
    parser.add_argument('output', type=Path, help='new directory outside the source and build')
    args = parser.parse_args()
    source, build, output = (p.resolve() for p in (args.source, args.build, args.output))
    if output.is_relative_to(source) or output.is_relative_to(build):
        parser.error('capture outside source and build')
    script = ROOT / 'scripts/grpc-load-smoke.py'
    harness = runpy.run_path(str(script))
    alloc = args.mode == 'counts'
    record = harness['verified_build'](build / 'build.json', build / 'rpc-bench', source,
                                       require_allocation_counts=alloc)
    if record['source']['commit'] != SOURCE or record['allocation_counts'] != alloc:
        raise ValueError('incorrect source revision or allocation instrumentation')
    trace = shutil.which('strace') if args.mode == 'syscalls' else None
    if args.mode == 'syscalls' and not trace:
        raise ValueError('strace required for syscall capture')
    output.mkdir(parents=True, exist_ok=False)
    rows = []
    result = dict(mode=args.mode, source=record['source'], tools=record['tools'],
                  command=record['command'], binary_sha256=record['binary_sha256'],
                  harness_sha256=hashlib.sha256(script.read_bytes()).hexdigest(),
                  kernel=platform.release(), machine=platform.machine(),
                  cpu_model=next(line.split(':', 1)[1].strip() for line in
                                 Path('/proc/cpuinfo').read_text().splitlines() if line.startswith('model name')),
                  affinity=sorted(os.sched_getaffinity(0)), clock_ticks_per_second=os.sysconf('SC_CLK_TCK'),
                  cpu_quota_period=Path('/sys/fs/cgroup/cpu.max').read_text().strip(),
                  strace_version=subprocess.check_output([trace, '--version'], text=True).splitlines()[0] if trace else None,
                  cgroup_start=cpu_stat(), cells=rows)
    options = SimpleNamespace(binary=build / 'rpc-bench', source_checkout=source, duration=30,
                              allocation_counts=alloc, context_switches=alloc, strace=trace)
    for block, messages, server, count in schedule(args.mode):
        options.rpc_count = count
        size = 4096 // messages
        cell = dict(pair=('native', 'prost', server, 'prost'), shape='server_stream',
                    payload_bytes=1024, request_bytes=1024, response_bytes=size, stream_messages=messages,
                    tls=False, compression='identity', connections=1, in_flight=8, repeat=block)
        directory = output / f'cell-{len(rows):03d}'
        run = harness['run_cell'](options, cell, directory)
        if not run['passed']:
            raise RuntimeError(f"{directory}: {run.get('error')}")
        metrics = run['metrics']
        if (metrics['payload_request_bytes'], metrics['payload_response_bytes'],
            metrics['payload_validation']) != (1024, size, 'length-only'):
            raise ValueError('actual workload differs from requested')
        row = dict(block=block, messages=messages, server_transport=server, rpc_count=metrics['successful_rpcs'])
        if args.mode == 'timing':
            row.update(duration_ns=metrics['duration_nanos'], qps=metrics['throughput_qps'],
                       p99_ns=metrics['e2e_latency_nanos']['p99_nanos'],
                       client_cpu_s=run['client_lifetime_cpu_seconds'],
                       server_cpu_s=run['server_cpu_during_client_seconds'])
        elif alloc:
            for side in ('client', 'server'):
                row[side] = {**run['context_switch_totals'][side]['counts'],
                             **{k: run['allocation_totals'][side][k] for k in ('allocations', 'requested_bytes')}}
        else:
            for side in ('client', 'server'):
                counters = run['syscall_totals'][side]
                row[side] = dict(total=counters['calls'], errors=counters['errors'],
                                 selected={name: counters['syscall_counts'].get(name, dict(calls=0, errors=0))
                                           for name in (*WRITES, 'futex')})
        rows.append(row)
    result['cgroup_end'] = cpu_stat()
    (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    print(f'{len(rows)} successful {args.mode} cells at {output}')


if __name__ == '__main__':
    main()
