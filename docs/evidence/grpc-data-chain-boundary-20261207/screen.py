#!/usr/bin/env python3
"""Count trailers sharing a socket write with DATA from the same HTTP/2 response."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import platform
import runpy
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'grpc-stream-shapes-20261203'))
import fd_writes
import h2_frames
from run import ROOT, SOURCE


def classify(server, client, count):
    wire, peer, writes, frames = h2_frames.verified_stream(server, client, count)
    verified = [(lo, hi, kind, int.from_bytes(wire[lo+5:lo+9], 'big') & 0x7fffffff)
                for lo, hi, kind in frames if hi <= len(peer)]
    results = Counter()
    for start, end, kind, stream_id in verified:
        if kind != 'trailing_HEADERS':
            continue
        write = next(((lo, hi) for lo, hi, _ in writes if lo <= start and end <= hi), None)
        if write is None:
            results['trailer_split_across_writes'] += 1
            continue
        lo, hi = write
        if hi > len(peer):
            results['write_extends_beyond_peer_read'] += 1
            continue
        touched = [(t, s) for a, b, t, s in verified if a < hi and b > lo]
        if ('DATA', stream_id) in touched:
            results['same_stream_data'] += 1
        elif all(t in ('initial_HEADERS', 'trailing_HEADERS') for t, _ in touched):
            results['headers_only'] += 1
        else:
            results['other_frames'] += 1
    if sum(results.values()) != count:
        raise ValueError('incomplete trailer accounting')
    data_lengths = Counter(b-a-9 for a, b, kind, _ in verified if kind == 'DATA')
    return dict(trailers=results, data_frame_payload_bytes=data_lengths,
                sent_bytes=len(wire), peer_verified_bytes=len(peer),
                sent_sha256=hashlib.sha256(wire).hexdigest(), peer_sha256=hashlib.sha256(peer).hexdigest())


def schedule():
    for block, count in enumerate((32, 64), 1):
        for messages, sizes in ((4, (1012, 1013)), (16, (244, 245))):
            for size in (sizes if block == 1 else sizes[::-1]):
                for server in (('native', 'tonic') if block == 1 else ('tonic', 'native')):
                    yield block, count, messages, size, server


def summary(data):
    rows = data['cells']
    if ([(r['block'], r['rpcs'], r['messages'], r['reply_bytes'], r['server']) for r in rows]
            != list(schedule()) or data['source']['commit'] != SOURCE):
        raise ValueError('unexpected matrix or source')
    for messages, size, server in sorted({(r['messages'], r['reply_bytes'], r['server']) for r in rows}):
        cells = [r for r in rows if (r['messages'], r['reply_bytes'], r['server']) == (messages, size, server)]
        counts = Counter()
        data_lengths = Counter()
        # These payloads have six bytes of protobuf and five bytes of gRPC framing per reply.
        full_size = messages * (size + 11)
        full_without_shared_trailers = 0
        total = 0
        for row in cells:
            if 'unverified' in row:
                print('unverified:', row['block'], messages, size, server, row['unverified'])
                continue
            if sum(row['trailers'].values()) != row['rpcs'] or row['peer_verified_bytes'] > row['sent_bytes']:
                raise ValueError('invalid delivery accounting')
            if row['peer_verified_bytes'] == row['sent_bytes'] and row['peer_sha256'] != row['sent_sha256']:
                raise ValueError('full-stream checksum mismatch')
            total += row['rpcs']
            counts.update(row['trailers'])
            lengths = {int(length): count for length, count in row['data_frame_payload_bytes'].items()}
            data_lengths.update(lengths)
            # Each full response occupies one DATA frame. At most one such frame
            # per RPC can share a write with that RPC's trailers.
            full = lengths.get(full_size, 0)
            shared = row['trailers'].get('same_stream_data', 0)
            full_without_shared_trailers += max(0, full - shared)
        at_least_4k = sum(count for length, count in data_lengths.items() if length >= 4096)
        print(messages, size, server, f"{counts['same_stream_data']}/{total}", 'trailers with same-stream DATA,',
              f'{data_lengths[full_size]}/{sum(data_lengths.values())} DATA frames carry the full response,',
              f'{at_least_4k} DATA frames >= 4096 B, at least {full_without_shared_trailers} full responses with separate trailers')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', type=Path, help='summarize a saved matrix without tracing')
    parser.add_argument('--source', type=Path, help='clean source checkout')
    parser.add_argument('--build', type=Path, help='verified uninstrumented build directory')
    parser.add_argument('--output', type=Path, help='new JSON output path')
    args = parser.parse_args()
    if args.check:
        return summary(json.loads(args.check.read_text()))
    if not args.source or not args.build or not args.output or args.output.exists():
        parser.error('supply --source, --build and a new --output')
    binary = args.build.resolve() / 'rpc-bench'
    harness = runpy.run_path(str(ROOT / 'scripts/grpc-load-smoke.py'))
    built = harness['verified_build'](binary.parent / 'build.json', binary, args.source.resolve(),
                                      require_allocation_counts=False)
    if built['source']['commit'] != SOURCE or built['allocation_counts']:
        raise ValueError('use the pinned uninstrumented binary')
    rows = []
    for block, count, messages, size, server in schedule():
        with tempfile.TemporaryDirectory() as tmp:
            try:
                result = fd_writes.run_cell(binary, server, count, harness, Path(tmp), frames=True,
                                            messages=messages, response_bytes=size, frame_classifier=classify)
            except ValueError as err:
                result = dict(unverified=str(err))
        rows.append(dict(block=block, rpcs=count, messages=messages, reply_bytes=size, server=server, **result))
    data = dict(source=built['source'], binary_sha256=built['binary_sha256'], tools=built['tools'],
                kernel=platform.release(), machine=platform.machine(),
                strace=subprocess.check_output(['strace', '--version'], text=True).splitlines()[0], cells=rows)
    args.output.write_text(json.dumps(data, indent=2) + '\n')
    summary(data)


if __name__ == '__main__':
    main()
