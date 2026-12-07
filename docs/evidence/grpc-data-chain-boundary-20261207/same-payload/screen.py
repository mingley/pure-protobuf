"""Controlled chain/copy trial with the same fixed native rpc-bench client."""
from collections import Counter
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import resource
import signal
import struct
import subprocess as sp
import sys
import tempfile
import time


def capture(args, phase, block, mode, size, n, gap):
    warm = 8 if phase == 'wire' else 32
    rate = 128 if phase == 'wire' or gap else 1024
    env = dict(os.environ, TOKIO_WORKER_THREADS='2')
    env.pop('PBRS_PROBE_COPY_4096', None)
    if mode == 'copy': env['PBRS_PROBE_COPY_4096'] = '1'
    common = ['--codec=prost','--compression=identity','--payload-pattern=noise','--payload-seed=7',
              '--req-bytes=1024',f'--resp-bytes={size}']
    with tempfile.TemporaryDirectory() as folder:
        p = Path(folder)
        if mode == 'tonic' or args.full_server_cli:
            transport = 'tonic' if mode == 'tonic' else 'native'
            binary = args.tonic if mode == 'tonic' else args.server
            server = [binary, 'load-server', '--port=0', '--transport='+transport,
                      '--response-channel-depth=8',f'--reply-gap-ms={gap}',*common]
        else:
            server = [args.server, str(size), str(gap)]
        server = ['taskset','-c','4',*map(str,server)]
        client = ['taskset','-c','1',str(args.client),'load','--transport=native','--shape=server_stream',
                  '--stream-msgs=4','--connections=1','--max-in-flight=32','--first-response-latency',
                  '--distribution=constant',f'--rate={rate}','--duration-secs=5',f'--warmup-rpcs={warm}',
                  f'--rpc-count={n}',f'--output={p}/out.json',*common]
        ce = env.copy()
        if phase == 'alloc':
            for name, settings in [('client',ce),('server',env)]:
                (p/name).write_bytes(bytes(16))
                settings.update(LD_PRELOAD=str(args.allocator), PBRS_ALLOC_FILE=str(p/name))
        if phase == 'wire':
            trace = ['strace','-f','-qq','-yy','-xx','-v','-s','131072','-e']
            server = trace+['trace=accept,accept4,write,writev,sendto,sendmsg,sendmmsg','-o',str(p/'strace')]+server
            client = trace+['trace=recvfrom','-o',str(p/'ctrace')]+client
        log = p/'server.log'
        with log.open('w') as handle, sp.Popen(server,env=env,stdout=handle,stderr=handle) as srv:
            try:
                ready = dict(a.split('=',1) for a in obs.line(log,'READY ',0,srv).split())
                assert ready['transport'] == ('tonic' if mode == 'tonic' else 'native')
                assert ready['response_channel_depth']=='8' and ready['payload_response_bytes']==str(size)
                assert ready['payload_validation']=='full-body'
                cpu = obs.runtime_ns(srv.pid)
                usage = obs.client_cpu()
                cg = obs.cgroup()
                if phase == 'alloc':
                    before = struct.unpack('=QQ',(p/'server').read_bytes())
                start = time.time_ns()
                result = sp.run(client+['--server_addr='+ready['addr']],env=ce,capture_output=True,text=True,timeout=10)
                end = time.time_ns()
                stop = obs.runtime_ns(srv.pid)
                diff = sum(stop[k]-v for k,v in cpu.items())
                client_ns = round((obs.client_cpu()-usage)*1e9)
                throttle = obs.cgroup()['throttled_usec']-cg['throttled_usec']
                r = json.loads((p/'out.json').read_bytes())
                counts = {k:r[k] for k in route.GOOD+route.BAD+('status_errors',)}
                assert r['payload_validation'] == 'full-body' and r['payload_response_bytes'] == size
                assert r['payload_request_bytes'] == 1024 and r['payload_seed'] == 7
                assert r['warmup_successful_rpcs']==warm and counts['offered_rpcs']==n
                assert counts['successful_rpcs']+counts['queue_overflows']==n
                assert all(counts[k]==counts['successful_rpcs'] for k in route.GOOD[1:])
                assert all(counts[k]==0 for k in ('timeouts','failed_rpcs','unfinished_rpcs'))
                assert counts['unstarted_rpcs']==counts['queue_overflows']
                assert counts['status_errors'] == ({'QUEUE_OVERFLOW': counts['queue_overflows']} if counts['queue_overflows'] else {})
                assert (result.returncode == 0) == (counts['queue_overflows'] == 0)
                row = dict(phase=phase,block=block,mode=mode,size=size,n=n,gap_ms=gap,rate=rate,warm=warm,
                           start_ns=start,end_ns=end,counts=counts,exit=result.returncode)
                if phase=='timing' or phase=='control':
                    assert set(cpu)==set(stop)
                    row.update(server_ns=diff,client_ns=client_ns,throttled_us=throttle,
                               qps=r['throughput_qps'], duration_ns=r['duration_nanos'])
                    row['p99_ns']={k:r[k+'_nanos'].get('p99_nanos', r[k+'_nanos'].get('p99')) for k in
                                   ('first_response_latency','service_latency','e2e_latency','scheduling_lag')}
                if phase=='alloc':
                    client_alloc = struct.unpack('=QQ',(p/'client').read_bytes())
                    server_alloc = struct.unpack('=QQ',(p/'server').read_bytes())
                    row.update(client_alloc=client_alloc,server_alloc=[v-a for v,a in zip(server_alloc,before)])
            finally:
                if phase=='wire':
                    children=sp.check_output(['ps','-o','pid=','--ppid',str(srv.pid)],text=True).split()
                    for child in children: os.kill(int(child),signal.SIGTERM)
                else: srv.terminate()
                srv.wait(timeout=5)
        if phase=='wire' and counts['successful_rpcs']==n:
            row['wire']=route.wire_counts(args.repo,p/'strace',p/'ctrace',n+warm,size)
        return row


def schedule(phase):
    if phase=='wire':
        for size in (1012,1013,1014):
            for mode in ('chain','copy','tonic'):
                yield 1,mode,size,24,0
    elif phase=='control':
        for mode in ('chain','copy','tonic'):
            yield 1,mode,1013,32,10
    else:
        orders=[('chain','copy','tonic'),('tonic','copy','chain'),('copy','chain','tonic'),('tonic','chain','copy')]
        for b,order in enumerate(orders[:2] if phase=='alloc' else orders):
            for i,mode in enumerate(order):
                count=(128,256) if phase=='alloc' else (512,1024)
                for n in (count if (i+b)%2==0 else count[::-1]):
                    yield b+1,mode,1013,n,0


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for x in ('server','tonic','client','repo','allocator','out'):
        p.add_argument('--'+x,required=True,type=Path)
    p.add_argument('--full-server-cli', action='store_true', help='Native endpoint has the normal rpc-bench load-server CLI')
    p.add_argument('phase',choices=('wire','control','timing','alloc'))
    a=p.parse_args()
    base=a.repo/'docs/evidence/grpc-data-chain-boundary-20261207/warmed-load'
    sys.path.insert(0,str(base))
    import runpy,types
    route = types.SimpleNamespace(**runpy.run_path(str(base/'screen.py')))
    obs=types.SimpleNamespace(**runpy.run_path(str(a.repo/'docs/evidence/grpc-response-channel-depth-20261207/screen.py')))
    hashes={k:hashlib.sha256(getattr(a,k).read_bytes()).hexdigest() for k in ('client','tonic','server','allocator')}
    rows=[]
    for spec in schedule(a.phase):
        row=capture(a,a.phase,*spec)
        rows.append(row)
        print(spec,row['counts']['successful_rpcs'],row.get('wire',{}).get('own_trailer_shared'),flush=True)
        a.out.write_bytes(gzip.compress(json.dumps(dict(hashes=hashes,cells=rows),separators=(',',':')).encode(),mtime=0))
