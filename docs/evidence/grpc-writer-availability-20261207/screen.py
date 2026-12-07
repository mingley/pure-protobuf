#!/usr/bin/env python3
"""Replay the instrumented server against the clean native client from the same source."""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import selectors
import subprocess
import tempfile
import time

SHA = '84a79e840bca6f58665ed1d275e9dd1063036c75'
GOOD = ('offered_rpcs', 'attempted_rpcs', 'dispatched_rpcs', 'completed_rpcs', 'successful_rpcs', 'first_response_samples')
ZERO = ('failed_rpcs', 'timeouts', 'queue_overflows', 'unfinished_rpcs', 'unstarted_rpcs')

def schedule():
    order = [(4, 1), (16, 1), (16, 8), (4, 8)]
    for count, seq in [(32, order), (64, reversed(order))]:
        for msgs, cap in seq:
            yield msgs, cap, count, 0
    for msgs in [4, 16]:
        yield msgs, 1, 1, 50

def inspect(cell):
    msgs, cap, n, gap = cell['spec']
    m = cell['client']
    assert all(m[k] == n for k in GOOD) and all(m[k] == 0 for k in ZERO) and m['status_errors'] == {}, m
    if gap:
        # One successful call, so no percentile pairing or averaging ambiguity.
        assert m['service_ns'] - m['first_ns'] > gap * (msgs - 2) * 1_000_000
    rows = []
    for line in cell['events'].splitlines():
        kind, sid, size, own, free, minimum, pending, writes, stops = line.split()
        rows.append((kind,int(sid),int(size),own,int(free),int(minimum),int(pending),int(writes),int(stops)))
    by_stream = defaultdict(list)
    for i,r in enumerate(rows):
        by_stream[r[1]].append(i)
    assert len(by_stream) == n
    counts = defaultdict(Counter)
    for sid, indexes in by_stream.items():
        sequence = [rows[i][0] for i in indexes]
        assert sequence[0] == 'H' and sequence[-1] == 'T'
        assert sequence[1:-1] and set(sequence[1:-1]) == {'D'}
        assert sum(rows[i][2] for i in indexes[1:-1]) == 4080
        i, trailer = indexes[-2:]
        _,_,size,own,free,minimum,pending,writes,stops = rows[i]
        next_frame = rows[i+1]
        assert own in ('T', '-') and minimum > 0
        assert rows[trailer][7] >= next_frame[7] >= writes
        partial = len(sequence) > 3
        counts['data_frames_per_stream'][len(sequence)-2] += 1
        counts['last_data_bytes'][size] += 1
        counts['own_head'][own] += 1
        counts['capacity_ready'][str(pending == 0 and free >= minimum)] += 1
        counts['pending'][pending] += 1
        counts['free_minmax']['lo'] = min(counts['free_minmax'].get('lo',free),free)
        counts['free_minmax']['hi'] = max(counts['free_minmax'].get('hi',free),free)
        counts['minimum'][minimum] += 1
        counts['next'][('self-' if next_frame[1] == sid else 'other-') + next_frame[0]] += 1
        counts['stops'][stops] += 1
        counts['writes_before_own_trailer'][rows[trailer][7] - writes] += 1
        if pending == 0 and free >= minimum and rows[trailer][7] != writes and next_frame[1] != sid:
            counts['ready_other_then_write']['streams'] += 1
        counts['own_and_write'][own+('/write' if rows[trailer][7] != writes else '/no-write')] += 1
        counts['own_and_shape'][own+('/split' if partial else '/whole')] += 1
    return {k:dict(c) for k,c in counts.items()}

def run(client, server, spec):
    msgs,cap,n,gap = spec
    size = 1009 if msgs == 4 else 244
    env = dict(os.environ, TOKIO_WORKER_THREADS='2')
    common = ['--codec=prost','--req-bytes=1024', f'--resp-bytes={size}', '--payload-pattern=noise','--payload-seed=7','--compression=identity']
    with tempfile.TemporaryDirectory() as tmp:
        trace = Path(tmp)/'trace'
        mfile = Path(tmp)/'rpc.json'
        server_args = [server, 'load-server', '--port=0', '--transport=native',f'--reply-gap-ms={gap}', *common]
        with subprocess.Popen(server_args, stdout=subprocess.PIPE, text=True,
                              env=dict(env,PBRS_WRITER_PROBE=str(trace))) as srv:
            try:
                with selectors.DefaultSelector() as sel:
                    sel.register(srv.stdout, selectors.EVENT_READ)
                    assert sel.select(10), 'server readiness timeout'
                ready = srv.stdout.readline().strip()
                assert ready.startswith('READY '), ready
                conf = dict(k.split('=',1) for k in ready.split()[1:])
                assert conf['addr'].startswith('127.0.0.1:') and conf['transport']=='native'
                assert conf['payload_validation']=='full-body' and conf['payload_pattern']=='noise' and conf['payload_seed']=='7'
                assert conf['payload_request_bytes']=='1024' and conf['payload_response_bytes']==str(size)
                assert conf['compression']=='identity' and int(conf.get('reply_gap_ms', 0))==gap
                args = [client, 'load','--transport=native','--shape=server_stream',f'--stream-msgs={msgs}',
                        '--connections=1',f'--max-in-flight={cap}','--distribution=closed',f'--rpc-count={n}',
                        '--duration-secs=10','--first-response-latency',f'--server_addr={conf["addr"]}',f'--output={mfile}',*common]
                subprocess.run(args, check=True, env=env, timeout=15,stdout=subprocess.DEVNULL)
                metrics = json.loads(mfile.read_text())
                assert metrics['payload_validation']=='full-body' and metrics['payload_request_bytes']==1024
                assert metrics['payload_response_bytes']==size and metrics['payload_pattern']=='noise' and metrics['payload_seed']==7
                for _ in range(150):
                    if trace.exists() and trace.stat().st_size: break
                    time.sleep(.02)
                selected = {k:metrics[k] for k in (*GOOD,*ZERO,'status_errors')}
                if gap:
                    selected['first_ns'] = metrics['first_response_latency_nanos']['p50_nanos']
                    selected['service_ns'] = metrics['service_latency_nanos']['p50_nanos']
                return dict(spec=spec,client=selected,events=trace.read_text())
            finally:
                srv.terminate()
                srv.wait(timeout=3)

def main():
    p = argparse.ArgumentParser(__doc__)
    p.add_argument('--client', type=Path)
    p.add_argument('--server', type=Path)
    p.add_argument('--output', type=Path, default=Path(__file__).with_name('cells.json'))
    p.add_argument('--check', action='store_true')
    args = p.parse_args()
    if args.check:
        doc = json.loads(args.output.read_text())
    else:
        client, server = [str(path.resolve(strict=True)) for path in (args.client,args.server)]
        doc = dict(source=SHA, affinity=sorted(os.sched_getaffinity(0)), tokio_workers=2,
                   client_sha256=hashlib.sha256(Path(client).read_bytes()).hexdigest(),
                   server_sha256=hashlib.sha256(Path(server).read_bytes()).hexdigest(),cells=[])
        for spec in schedule():
            cell = run(client,server,spec)
            inspect(cell)
            doc['cells'].append(cell)
            args.output.write_text(json.dumps(doc,indent=1)+'\n')
    assert doc['source']==SHA and [tuple(c['spec']) for c in doc['cells']]==list(schedule())
    for cell in doc['cells']:
        print(cell['spec'], json.dumps(inspect(cell),separators=(',',':')))
if __name__=='__main__':
    main()
