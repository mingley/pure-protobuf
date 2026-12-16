"""Split time before response headers on one local plaintext server connection."""
import argparse
import gzip
from hashlib import sha256
import json
import math
import os
from pathlib import Path
from runpy import run_path
import select
import signal
from statistics import median
from struct import Struct
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
SOCKET = Path('docs/evidence/rx-10f')
F = run_path(str(SOCKET/'delivery.py'))
require, cpu = F['require'], F['MATRIX']['cpu_stat']
PIN = run_path(str(HERE/'prepare.py'))['PIN']
ENTRY = Struct('<7Q')
STEPS = ('receive', 'waiting', 'admit', 'schedule', 'respond', 'queue', 'write', 'first')


def read(trace, marks, count):
    return intervals(trace, ENTRY.iter_unpack(marks), count)


def intervals(trace, entries, count):
    # Reuse RX-10f's per-stream request, response, DATA byte and END_STREAM checks.
    events = F['parse'](trace, count)
    trace.seek(0)
    n = int.from_bytes(trace.read(4), 'little')
    trace.seek(16)
    starts = {}
    for ns, sid, _, _, kind, _, out, _ in F['EVENT'].iter_unpack(trace.read(n * F['EVENT'].size)):
        if not out and sid and kind in (0, 1):
            starts.setdefault(sid, [ns])[1:] = [ns]
    records = []
    for sid, row, event in zip(range(1, 2 * count, 2), entries, events['calls'], strict=True):
        arrival, last = starts[sid]
        pending, data, accepted, admitted, polled, queued, encoded = row
        head = last + event[0]
        times = (arrival, pending, accepted, admitted, polled, queued, encoded, head, head + event[1])
        spans = [b - a for a, b in zip(times, times[1:])]
        records.append([*spans, last - arrival, data - arrival])
    return records


def validate(calls, count):
    require(len(calls) == count, 'short capture')
    for spans in calls:
        require(len(spans) == 10 and all(type(d) is int and d >= 0 for d in spans), 'out of order')
        wire, data = spans[-2:]
        # A pending handler may see the final request DATA only on a later poll.
        require(max(wire, spans[0]) <= data <= sum(spans[:5]), 'request DATA outside stream')


def run(stock, instrumented, observer, job, count, folder, decode=read):
    on = job[-1]
    server, client = F['commands'](job, count)
    env = dict(os.environ, TOKIO_WORKER_THREADS='2')
    marks = folder/'times.bin'
    with tempfile.TemporaryFile() as log, tempfile.TemporaryFile() as trace:
        options = dict(env=env)
        if on:
            trace.truncate(16 + (32 * count + 256) * F['EVENT'].size)
            options = dict(env=dict(env, LD_PRELOAD=str(observer), RX10_TRACE_FD=str(trace.fileno()),
                                    RX10_COUNT=str(count), RX10_STAGES=str(marks)), pass_fds=(trace.fileno(),))
        with subprocess.Popen([instrumented if on else stock, *server[1:]], cwd=folder,
                              stdout=subprocess.PIPE, stderr=log, text=True, **options) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], 'readiness timeout')
                line = proc.stdout.readline()
                require(line.startswith('READY '), 'server readiness')
                ready = dict(word.split('=', 1) for word in line.split()[1:])
                addr = ready.pop('addr')
                require(addr == '127.0.0.1:' + ready.pop('port'), 'local address')
                subprocess.run([stock, *client[1:], '--server_addr=' + addr], cwd=folder, env=env,
                               check=True, stdout=subprocess.DEVNULL, timeout=30)
                require(proc.poll() is None, 'server exited')
                if on:
                    proc.send_signal(signal.SIGUSR1)
                    for _ in range(500):
                        if marks.exists() or proc.poll() is not None:
                            break
                        time.sleep(.01)
                    require(marks.is_file(), 'no server snapshot')
            except BaseException:
                log.seek(0)
                print(log.read().decode(errors='replace')[-2048:])
                raise
            finally:
                F['BENCH']['stop'](proc)
        spans = decode(trace, marks.read_bytes(), count) if on else []
    if on:
        marks.unlink()
    metrics = json.loads((folder/'metrics.json').read_text())
    (folder/'metrics.json').unlink()
    return dict(job=job, ready=ready, commands=[server, client], metrics=metrics, spans=spans)


def check(row, job, count):
    m = row['metrics']
    # Socket parsing runs during capture. The archive retains the per-stream
    # spans and histograms, sufficient to recompute both summaries.
    F['check'](dict(row, job=(*job[:-1], False), events=None), (*job[:-1], False), count)
    require(tuple(row['job']) == job, 'wrong job')
    validate(row['spans'], count if job[-1] else 0)
    require(m['first_response_samples'] == count, 'first reply count')


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def capture(stock, instrumented, output, pilot, *, pin=PIN, decode=read, check_row=check):
    count = 128 if pilot else 4096
    data = dict(source=pin, count=count, stock=digest(stock), traced=digest(instrumented),
                cpus=sorted(os.sched_getaffinity(0)), rows=[])
    require(data['stock'] != data['traced'], 'expected two binaries')
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        observer = folder/'observer.so'
        subprocess.run(['cc', '-O2', '-Wall', '-Wextra', '-Werror', '-shared', '-fPIC', '-pthread',
                        SOCKET/'socket.c', '-o', observer], check=True)
        data['observer'] = digest(observer)
        data['start'] = cpu()
        for job in F['jobs'](pilot):
            row = run(stock, instrumented, observer, job, count, folder, decode)
            check_row(row, job, count)
            data['rows'].append(row)
            print(job, row['metrics']['first_response_latency_nanos']['p99_nanos'], flush=True)
        data['end'] = cpu()
    require(data['stock'] == digest(stock) and data['traced'] == digest(instrumented), 'binary changed')
    with output.open('xb') as f:
        f.write(gzip.compress(json.dumps(data, separators=(',', ':')).encode(), mtime=0))


def p99(nums):
    return sorted(nums)[math.ceil(len(nums) * .99) - 1] / 1000


def report(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    n = data['count']
    require(n in (128, 4096) and data['source'] == PIN and data['stock'] != data['traced'], 'capture')
    print(data['source'], n*len(data['rows']), 'calls,', data['end']['nr_throttled'] - data['start']['nr_throttled'], 'throttles')
    grouped = {}
    for row, job in zip(data['rows'], F['jobs'](n == 128), strict=True):
        check(row, job, n)
        grouped.setdefault(job[1:], []).append(row)
    for key, group in sorted(grouped.items()):
        first = [r['metrics']['first_response_latency_nanos']['p99_nanos'] / 1000 for r in group]
        print(*key, 'client p99', round(median(first), 2), [round(v, 1) for v in first])
        if not key[-1]:
            continue
        # Condition on the same slow streams, not the worst 1% of each stage.
        calls = [r['spans'] for r in group]
        slow = [sorted(rows, key=lambda c: sum(c[:7]) - c[8])[-math.ceil(n/100):] for rows in calls]
        print('  request end to headers', [round(p99([sum(c[:7])-c[8] for c in rows]), 2) for rows in calls])
        for i, label in enumerate(STEPS):
            times = [p99([c[i] for c in rows]) for rows in calls]
            means = [sum(c[i] for c in rows)/len(rows)/1000 for rows in slow]
            print(f'  {label:10} p99 {median(times):.2f} slow mean {median(means):.2f}', [round(t, 1) for t in means])
        print('  late DATA', [sum(c[9] > sum(c[:4]) for c in rows) for rows in calls])
        print('  split reads', [sum(c[8] != 0 for c in rows) for rows in calls])
        # Check the pre-header differences after requiring the request's
        # END_STREAM DATA to be in memory before the selected interval.
        for i, label in [(2, 'admit'), (4, 'respond')]:
            ready = [[c for c in rows if c[9] <= sum(c[:i])] for rows in calls]
            if not all(ready):
                print('  no ready DATA before', label)
                continue
            print('  ready before', label, [len(rows) for rows in ready],
                  [round(p99([c[i] for c in rows]), 2) for rows in ready])
        same_read = [[c for c in rows if not c[8]] for rows in calls]
        print('  single read wait p99',
              [round(p99([c[1] for c in rows]), 2) for rows in same_read])


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('--capture', nargs=2, type=Path, metavar=('STOCK', 'INSTRUMENTED'))
    p.add_argument('--pilot', action='store_true')
    p.add_argument('--data', type=Path, default=HERE/'stages.json.gz')
    args = p.parse_args()
    if args.capture:
        capture(*(file.resolve() for file in args.capture), args.data, args.pilot)
    report(args.data)
