#!/usr/bin/env python3
"""Summarize the matched run's per-block endpoint measurements."""

import argparse
import itertools
import json
from pathlib import Path
from statistics import median


HERE = Path(__file__).resolve().parent
TYPES = ('native', 'tonic')


def read(path, mode, blocks, counts):
    data = json.loads(path.read_text())
    rows = {(r['block'], r['shape'], r['client'], r['server'], r['rpc_count']): r for r in data['cells']}
    expected = set(itertools.product(range(1, blocks + 1), ('unary', 'server_stream'), TYPES, TYPES, counts))
    if data['mode'] != mode or len(rows) != len(data['cells']) or set(rows) != expected:
        raise ValueError(f'unexpected cell matrix in {mode}')
    return data, rows


def server_comparison(timing_path, allocation_path):
    time, alloc = (json.loads(p.read_text()) for p in (timing_path, allocation_path))
    if (time['source'] != alloc['source'] or time['candidate']['source'] != alloc['candidate']['source']
            or time['mode'] != 'timing' or alloc['mode'] != 'allocations'):
        raise ValueError('inconsistent server comparison sources or modes')
    roles = ('baseline', 'candidate', 'tonic')
    def indexed(data, key_fields):
        result = {tuple(row[k] for k in key_fields): row for row in data['cells']}
        if len(result) != len(data['cells']):
            raise ValueError('duplicate comparison cell')
        return result
    times = indexed(time, ('block', 'messages', 'server_build'))
    counts = indexed(alloc, ('block', 'messages', 'server_build', 'rpc_count'))
    message_counts = (1, 4, 128)
    if set(times) != set(itertools.product(range(1, 7), message_counts, roles)):
        raise ValueError('incomplete server timing comparison')
    print('replies / server   QPS   p99 µs   server CPU µs/RPC   allocations/RPC   requested bytes/RPC')
    for msgs in message_counts:
        n = 256 if msgs == 128 else 1024
        for role in roles:
            rows = [times[b, msgs, role] for b in range(1, 7)]
            if any(r['rpc_count'] != 16 * n for r in rows):
                raise ValueError('unexpected timing RPC count')
            slopes = []
            for key in ('allocations', 'requested_bytes'):
                diff = []
                for b in (1, 2):
                    small, large = (counts[b, msgs, role, count]['allocations']['server'][key] for count in (n, 2*n))
                    diff.append((large - small) / n)
                slopes.append(median(diff))
            metrics = [median(r['qps'] for r in rows), median(r['p99_ns'] / 1000 for r in rows),
                       median(r['server_cpu_s'] * 1e6 / r['rpc_count'] for r in rows)]
            print(msgs, role, *(f'{v:.2f}' for v in metrics + slopes))
        for peer in ('baseline', 'tonic'):
            pairs = [(times[b, msgs, 'candidate'], times[b, msgs, peer]) for b in range(1, 7)]
            for key in ('qps', 'p99_ns'):
                ratios = [a[key] / b[key] for a, b in pairs]
                print(f'{msgs} candidate/{peer} {key}: {median(ratios):.3f} [{min(ratios):.3f}, {max(ratios):.3f}]')
    if len(counts) != 2 * 3 * len(roles) * 2:
        raise ValueError('unexpected server allocation comparison')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--timing', type=Path, default=HERE / 'timing.json')
    parser.add_argument('--allocations', type=Path, default=HERE / 'allocations.json')
    parser.add_argument('--compare-server', nargs=2, type=Path, metavar=('TIMING', 'ALLOCATIONS'))
    args = parser.parse_args()
    if args.compare_server:
        return server_comparison(*args.compare_server)
    timing, times = read(args.timing, 'timing', 4, [16384])
    alloc, counts = read(args.allocations, 'allocations', 2, [1024, 2048])
    if timing['source'] != alloc['source'] or timing['binary_sha256'] == alloc['binary_sha256']:
        raise ValueError('mismatched sources or allocator builds')
    print('shape / client / server   QPS   p50 µs   p99 µs   CPU µs/RPC (C/S)   allocs/RPC (C/S)   requested bytes/RPC (C/S)')
    for shape, client, server in itertools.product(('unary', 'server_stream'), TYPES, TYPES):
        rows = [times[i, shape, client, server, 16384] for i in range(1, 5)]
        service = [median(r[k] for r in rows) * scale for k, scale in
                   [('qps', 1), ('p50_ns', .001), ('p99_ns', .001),
                    ('client_cpu_s', 1e6 / 16384), ('server_cpu_s', 1e6 / 16384)]]
        slopes = []
        for counter, side in itertools.product(('allocations', 'requested_bytes'), ('client', 'server')):
            deltas = []
            for block in (1, 2):
                a, b = (counts[block, shape, client, server, n]['allocations'][side][counter] for n in (1024, 2048))
                deltas.append((b - a) / 1024)
            slopes.append(median(deltas))
        print(shape, client, server, *(f'{v:.1f}' for v in service + slopes))
    print('\nMedian paired native/Tonic ratios (throughput, p99, changed-endpoint CPU)')
    for shape, changed, peer in itertools.product(('unary', 'server_stream'), ('client', 'server'), TYPES):
        ratios = []
        for block in range(1, 5):
            keys = [(impl, peer) if changed == 'client' else (peer, impl) for impl in TYPES]
            native, tonic = (times[block, shape, client, server, 16384] for client, server in keys)
            ratios.append([native[k] / tonic[k] for k in ('qps', 'p99_ns', f'{changed}_cpu_s')])
        print(shape, changed, f'(fixed {peer} peer)', *(f'{median(x):.3f} [{min(x):.3f}, {max(x):.3f}]' for x in zip(*ratios)))


if __name__ == '__main__':
    main()
