#!/usr/bin/env python3
"""Classify server write attempts for four 1 KiB replies using strace's FD annotations."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import signal
import subprocess
import tempfile
import time

from run import ROOT, SOURCE, WRITES


def syscall_records(path):
    pending = {}
    for line in path.read_text().splitlines():
        tid, body = line.split(maxsplit=1)
        if body.startswith(('+++', '---')):
            continue
        if body.endswith('<unfinished ...>'):
            if tid in pending:
                raise ValueError('overlapping syscalls on one thread')
            pending[tid] = body.removesuffix('<unfinished ...>')
            continue
        if body.startswith('<... '):
            match = re.match(r'<\.\.\. (\w+) resumed>(.*)', body)
            if not match or tid not in pending:
                raise ValueError('unmatched strace continuation')
            start = pending.pop(tid)
            if not start.startswith(match[1] + '('):
                raise ValueError('strace continuation has wrong syscall')
            body = start + match[2]
        name, args = body.split('(', 1)
        value = re.search(r'\)\s+=\s+(-?\d+)', args)
        if not value:
            raise ValueError('incomplete syscall result: ' + name)
        yield name, args, int(value[1])
    if pending:
        raise ValueError('incomplete strace continuations')


def classify(path, address):
    totals = Counter()
    errors = Counter()
    byte_totals = Counter()
    sequence = hashlib.sha256()
    accepted = set()
    for name, args, result in syscall_records(path):
        if name in ('accept', 'accept4'):
            if result >= 0:
                accepted.add(result)
            continue
        match = re.match(r'(\d+)([^,]*),', args)
        if name not in WRITES or not match:
            raise ValueError('unrecognized write or descriptor')
        fd, descriptor = int(match[1]), match[2]
        if fd in accepted:
            category = 'accepted_tcp'
            if 'TCP:' in descriptor and '->' in descriptor and address + '->' not in descriptor:
                raise ValueError('unexpected accepted TCP address')
        elif 'eventfd' in descriptor:
            category = 'eventfd'
        elif fd == 1:
            category = 'stdout'
        elif fd == 2:
            category = 'stderr'
        else:
            category = 'other'
        key = (category, name)
        totals[key] += 1
        errors[key] += result < 0
        byte_totals[key] += max(0, result)
        # Digest normalized records in completion order; exclude payload, path, PID, fd and address.
        sequence.update(f'{category} {name} {result}\n'.encode())
    if len(accepted) != 1 or not any(k[0] == 'accepted_tcp' for k in totals):
        raise ValueError('expected a complete trace of exactly one accepted connection')
    return dict(digest=sequence.hexdigest(), operations=[
        dict(fd=k[0], syscall=k[1], calls=c, errors=errors[k], bytes=byte_totals[k])
        for k, c in sorted(totals.items())])


def run_cell(binary, server, count, harness, tmp, *, frames=False, messages=4, response_bytes=1024,
             frame_classifier=None):
    tcp_log, trace_log, metrics = (tmp / f for f in ('ready', 'server.trace', 'metrics.json'))
    server_cmd = [str(binary), 'load-server', '--port=0', f'--transport={server}',
                  '--codec=prost', '--compression=identity']
    string_options = ['-xx', '-v', '-s', '131072'] if frames else ['-s', '0']
    trace = ['strace', '-f', '-qq', '-yy', *string_options, '-e',
             'trace=' + ','.join(('accept', 'accept4', *WRITES)), '-o', str(trace_log)]
    env = {**os.environ, 'TOKIO_WORKER_THREADS': '2'}
    with tcp_log.open('w') as out:
        tracer = subprocess.Popen(trace + server_cmd, stdout=out, start_new_session=True, env=env)
        try:
            deadline = time.monotonic() + 10
            while not (ready := re.search(r'\baddr=(\S+)', tcp_log.read_text())):
                if tracer.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError('no server READY')
                time.sleep(0.01)
            address = ready[1]
            child, = subprocess.check_output(['ps', '-o', 'pid=', '--ppid', str(tracer.pid)], text=True).split()
            client_cmd = [str(binary), 'load', '--transport=native', '--codec=prost', '--shape=server_stream',
                          '--req-bytes=1024', f'--resp-bytes={response_bytes}', f'--stream-msgs={messages}', '--connections=1',
                          '--max-in-flight=8', '--duration-secs=30', '--compression=identity',
                          f'--rpc-count={count}', f'--server_addr={address}', f'--output={metrics}']
            if frames:
                client_cmd = ['strace', '-f', '-qq', '-yy', *string_options, '-e', 'trace=recvfrom',
                              '-o', str(tmp / 'client.trace'), *client_cmd]
            subprocess.run(client_cmd, env=env, stdout=subprocess.DEVNULL, check=True, timeout=45)
            report = json.loads(metrics.read_text())
            harness['validate_metrics'](report)
            if report['successful_rpcs'] != count:
                raise ValueError('fixed-count trace did not complete')
            os.kill(int(child), signal.SIGTERM)
            if tracer.wait(timeout=5) != -signal.SIGTERM:
                raise RuntimeError('traced server did not stop on SIGTERM')
        finally:
            if tracer.poll() is None:
                os.killpg(tracer.pid, signal.SIGKILL)
                tracer.wait()
    if frames:
        from h2_frames import classify_frames
        classify_bytes = frame_classifier or classify_frames
        return classify_bytes(syscall_records(trace_log), syscall_records(tmp / 'client.trace'), count)
    return classify(trace_log, address)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('build', type=Path)
    parser.add_argument('output', type=Path, help='new JSON file')
    parser.add_argument('--frames', action='store_true', help='verify HTTP/2 frames against client-received bytes')
    args = parser.parse_args()
    binary = args.build.resolve() / 'rpc-bench'
    harness = runpy.run_path(str(ROOT / 'scripts/grpc-load-smoke.py'))
    built = harness['verified_build'](binary.parent / 'build.json', binary, args.source.resolve(),
                                      require_allocation_counts=False)
    if built['source']['commit'] != SOURCE or built['allocation_counts'] or args.output.exists():
        raise ValueError('use the pinned uninstrumented binary and a new output file')
    rows = []
    for block in (1, 2):
        servers = ('native', 'tonic') if block == 1 else ('tonic', 'native')
        counts = (128, 256) if block == 1 else (256, 128)
        if args.frames:
            servers = ('native',)
            counts = (32, 64) if block == 1 else (64, 32)
        for server in servers:
            for count in counts:
                with tempfile.TemporaryDirectory() as tmp:
                    row = run_cell(binary, server, count, harness, Path(tmp), frames=args.frames)
                rows.append(dict(block=block, server=server, rpc_count=count, **row))
    data = dict(source=built['source'], binary_sha256=built['binary_sha256'],
                strace_version=subprocess.check_output(['strace', '--version'], text=True).splitlines()[0],
                cells=rows)
    args.output.write_text(json.dumps(data, indent=2) + '\n')
    print(f'{len(rows)} trace cells at {args.output}')


if __name__ == '__main__':
    main()
