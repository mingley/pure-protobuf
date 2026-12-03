#!/usr/bin/env python3
"""Validate and summarize the per-block fixed-body stream measurements."""
import argparse
import json
from pathlib import Path
from statistics import median

from run import MODES, SOURCE, WRITES, schedule


def index(filename, mode):
    data = json.loads(filename.read_text())
    if data['mode'] != mode or data['source']['commit'] != SOURCE:
        raise ValueError(f'wrong revision or mode in {filename}')
    keys = [(r['block'], r['messages'], r['server_transport'], r['rpc_count']) for r in data['cells']]
    if keys != list(schedule(mode)):
        raise ValueError(f'incomplete or reordered matrix in {filename}')
    return data, dict(zip(keys, data['cells']))


def descriptor_summary(path, source, binary):
    data = json.loads(path.read_text())
    if data['source'] != source or data['binary_sha256'] != binary:
        raise ValueError('descriptor trace used a different source or binary')
    rows = {(r['block'], r['server'], r['rpc_count']): r for r in data['cells']}
    expected = {(b, s, n) for b in (1, 2) for s in ('native', 'tonic') for n in (128, 256)}
    if len(rows) != len(data['cells']) or set(rows) != expected:
        raise ValueError('incomplete descriptor trace')
    for server in ('native', 'tonic'):
        for fd, call in [('accepted_tcp', 'sendto'), ('accepted_tcp', 'writev'), ('eventfd', 'write')]:
            slopes = []
            for block in (1, 2):
                totals = [sum(op['calls'] for op in rows[block, server, n]['operations']
                              if op['fd'] == fd and op['syscall'] == call) for n in (128, 256)]
                slopes.append((totals[1] - totals[0]) / 128)
            print(f'{server} four replies, {fd} {call}/RPC: {slopes[0]:.3f}, {slopes[1]:.3f}')


def frame_summary(path, source, binary):
    from collections import Counter

    data = json.loads(path.read_text())
    if data['source'] != source or data['binary_sha256'] != binary:
        raise ValueError('frame capture used a different source or binary')
    counts = Counter()
    keys = []
    for row in data['cells']:
        n = row['rpc_count']
        keys.append((row['block'], row['server'], n))
        groups = row['groups']
        suffix = sum(g['bytes'] for g in groups if g['alignment'] == 'unverified_suffix')
        if (sum(g['bytes'] for g in groups) != row['sent_bytes']
                or row['verified_bytes'] + suffix != row['sent_bytes']
                or row['frames']['initial_HEADERS'] != n or row['frames']['trailing_HEADERS'] != n
                or (suffix == 0 and row['wire_sha256'] != row['peer_sha256'])):
            raise ValueError('frame accounting mismatch')
        for g in groups:
            if g['syscall'] == 'sendto':
                counts[g['alignment'], g['frame_types']] += g['calls']
    if keys != [(1, 'native', 32), (1, 'native', 64), (2, 'native', 64), (2, 'native', 32)]:
        raise ValueError('unexpected frame capture matrix')
    for (alignment, labels), calls in sorted(counts.items()):
        print(f'sendto {alignment} {labels}: {calls}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    here = Path(__file__).resolve().parent
    for mode in MODES:
        parser.add_argument('--' + mode, type=Path, default=here / (mode + '.json'))
    parser.add_argument('--fd-writes', type=Path, default=here / 'fd-writes.json')
    parser.add_argument('--frames', type=Path, default=here / 'frames.json')
    args = parser.parse_args()
    sources, hashes, runs = [], [], []
    for mode in MODES:
        data, rows = index(getattr(args, mode), mode)
        sources.append((data['source'], data['harness_sha256'], data['tools']))
        hashes.append(data['binary_sha256'])
        runs.append(rows)
    if sources.count(sources[0]) != 3 or hashes[0] != hashes[2] or hashes[0] == hashes[1]:
        raise ValueError('source, harness or feature mismatch')
    times, counts, traces = runs
    for messages in (1, 4, 16):
        for side in ('native', 'tonic'):
            timeset = [times[b, messages, side, 16384] for b in range(1, 7)]
            qps = median(r['qps'] for r in timeset)
            p99 = median(r['p99_ns'] / 1000 for r in timeset)
            cpu = median(r['server_cpu_s'] * 1e6 / r['rpc_count'] for r in timeset)
            print(f'{messages} {side}: {qps:.0f} QPS, p99 {p99:.0f} µs, server CPU {cpu:.1f} µs/RPC')
            for label, matrix, n, select in [
                ('allocations', counts, 1024, lambda r: r['allocations']),
                ('requested bytes', counts, 1024, lambda r: r['requested_bytes']),
                ('process switches', counts, 1024, lambda r: r['voluntary'] + r['involuntary']),
                ('writes', traces, 128, lambda r: sum(r['selected'][k]['calls'] for k in WRITES)),
                ('writev', traces, 128, lambda r: r['selected']['writev']['calls']),
                ('futex', traces, 128, lambda r: r['selected']['futex']['calls']),
            ]:
                slopes = [(select(matrix[b, messages, side, 2*n]['server'])
                           - select(matrix[b, messages, side, n]['server'])) / n for b in (1, 2)]
                print(f"  {label}/RPC {median(slopes):.3f} [{slopes[0]:.3f}, {slopes[1]:.3f}]")
        for metric in ('qps', 'p99_ns'):
            ratios = [times[b, messages, 'native', 16384][metric]
                      / times[b, messages, 'tonic', 16384][metric] for b in range(1, 7)]
            print(f"  paired native/Tonic {metric}: {median(ratios):.3f}"
                  f" [{min(ratios):.3f}, {max(ratios):.3f}]; {sum(v > 1 for v in ratios)}/6 above 1")

    descriptor_summary(args.fd_writes, sources[0][0], hashes[0])
    frame_summary(args.frames, sources[0][0], hashes[0])


if __name__ == '__main__':
    main()
