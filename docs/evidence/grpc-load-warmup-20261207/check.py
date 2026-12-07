#!/usr/bin/env python3
"""Check application warmup over native/Tonic TCP peers on one live connection."""
import argparse
import gzip
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

GOOD = ('offered_rpcs', 'dispatched_rpcs', 'attempted_rpcs', 'completed_rpcs', 'successful_rpcs', 'first_response_samples')
BAD = ('timeouts', 'failed_rpcs', 'unfinished_rpcs', 'unstarted_rpcs', 'queue_overflows')
SHARED = ['--codec=prost', '--compression=identity', '--payload-pattern=noise', '--payload-seed=7',
          '--req-bytes=1024', '--resp-bytes=244']


def strace(calls, filename):
    return ['strace', '-f', '-qq', '-yy', '-xx', '-v', '-s', '131072', '-e', 'trace=' + calls, '-o', str(filename)]


def run_cell(binary, root, client, server, wire=False, mismatched_seed=False):
    env = dict(os.environ, TOKIO_WORKER_THREADS='2')
    warm, n = (3, 5) if wire else (16, 128)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        slog, clog, ready_log, metrics = (tmp / x for x in ('serversys', 'clientsys', 'ready', 'metrics'))
        server_command = ['taskset', '-c', '1', str(binary), 'load-server', '--port=0',
                          '--transport=' + server, '--response-channel-depth=8', *SHARED]
        if wire:
            server_command = strace('accept,accept4', slog) + server_command
        with ready_log.open('w') as ready_fd, subprocess.Popen(
                server_command, env=env, stdout=ready_fd, start_new_session=True) as srv:
            try:
                until = time.monotonic() + 8
                while not (ready := ready_log.read_text()).startswith('READY '):
                    if srv.poll() is not None or time.monotonic() >= until:
                        raise RuntimeError('server failed to become ready')
                    time.sleep(.01)
                config = dict(field.split('=', 1) for field in ready.strip().split()[1:])
                assert config['transport'] == server and config['compression'] == 'identity'
                assert config['response_channel_depth'] == '8' and config['payload_validation'] == 'full-body'
                client_command = ['taskset', '-c', '0', str(binary), 'load', '--server_addr=' + config['addr'],
                                  '--transport=' + client, '--shape=server_stream', '--stream-msgs=16',
                                  '--connections=1', '--max-in-flight=8', '--first-response-latency',
                                  '--distribution=constant', '--rate=200', '--duration-secs=10',
                                  f'--warmup-rpcs={warm}', f'--rpc-count={n}', f'--output={metrics}', *SHARED]
                if mismatched_seed:
                    client_command[client_command.index('--payload-seed=7')] = '--payload-seed=8'
                if wire:
                    client_command = strace('recvfrom', clog) + client_command
                result = subprocess.run(client_command, env=env, capture_output=True, text=True, timeout=20)
                if mismatched_seed:
                    assert result.returncode == 1 and not metrics.exists()
                    assert f'warmup RPC 1/{warm} failed' in result.stderr
                    return dict(client=client, server=server, client_exit=result.returncode,
                                measured_output_created=False, error=result.stderr.strip())
                if result.returncode:
                    raise RuntimeError(result.stdout + result.stderr)
                m = json.loads(metrics.read_text())
                assert m['warmup_successful_rpcs'] == warm and all(m[k] == n for k in GOOD)
                assert all(m[k] == 0 for k in BAD) and m['status_errors'] == {}
                assert m['payload_validation'] == 'full-body' and m['payload_seed'] == 7
                assert m['payload_request_bytes'] == 1024 and m['payload_response_bytes'] == 244
            finally:
                os.killpg(srv.pid, signal.SIGTERM)
                srv.wait(timeout=4)
        row = dict(client=client, server=server, warmup_successful_rpcs=warm,
                   counts={k: m[k] for k in (*GOOD, *BAD, 'status_errors')})
        if wire:
            sys.path.insert(0, str(root / 'docs/evidence/grpc-stream-shapes-20261203'))
            import fd_writes
            import h2_frames
            accepted = [fd for _, _, fd in fd_writes.syscall_records(slog) if fd >= 0]
            assert len(accepted) == 1, accepted
            received = b''.join(h2_frames.socket_bytes(op, args, rv)
                                for op, args, rv in fd_writes.syscall_records(clog) if rv > 0)
            totals = Counter()
            for lo, hi, label in h2_frames.frame_ranges(received, n + warm):
                if label == 'DATA':
                    stream = int.from_bytes(received[lo + 5:lo + 9], 'big') & 0x7fffffff
                    totals[stream] += hi - lo - 9
            assert len(totals) == n + warm and set(totals.values()) == {4080}
            row.update(accepted_connections=len(accepted), received_stream_ids=sorted(totals),
                       grpc_data_bytes_per_stream=4080,
                       received_bytes=len(received), received_sha256=hashlib.sha256(received).hexdigest())
        else:
            for phase in ('first_response_latency_nanos', 'service_latency_nanos', 'e2e_latency_nanos'):
                assert m[phase]['histogram']['total_count'] == n
            row['duration_ns'] = m['duration_nanos']
            row['latencies_ns'] = {k: m[k] for k in ('scheduling_lag_nanos', 'first_response_latency_nanos',
                                                       'service_latency_nanos', 'e2e_latency_nanos')}
        return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--repo', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    report = {'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
              'rate_per_s': 200, 'max_in_flight': 8, 'open_loop': [], 'wire': []}
    for client, server in [('native', 'native'), ('native', 'tonic'), ('tonic', 'tonic'), ('tonic', 'native')]:
        report['open_loop'].append(run_cell(binary, args.repo, client, server, False))
    for client, server in [('native', 'tonic'), ('tonic', 'native')]:
        report['wire'].append(run_cell(binary, args.repo, client, server, True))
    report['warmup_failure'] = run_cell(binary, args.repo, 'native', 'tonic', mismatched_seed=True)
    raw = (json.dumps(report, separators=(',', ':')) + '\n').encode()
    args.output.write_bytes(gzip.compress(raw, mtime=0) if args.output.suffix == '.gz' else raw)


if __name__ == '__main__':
    main()
