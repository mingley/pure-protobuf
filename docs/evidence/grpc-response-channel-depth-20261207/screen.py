#!/usr/bin/env python3
"""One fixed-client native/Tonic matrix with a controlled server response channel."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import resource
import signal
import subprocess as sp
import tempfile
import time

SOURCE = 'e756bdd1db8279024507901708d4dd288c5f18c7'
GOOD = ('offered_rpcs','dispatched_rpcs','attempted_rpcs','completed_rpcs','successful_rpcs','first_response_samples')
BAD = ('timeouts','failed_rpcs','unfinished_rpcs','unstarted_rpcs','queue_overflows')

def schedule(mode):
    blocks = 4 if mode=='timing' else 2
    for block in range(blocks):
        for messages in ((16,4) if block%2==0 else (4,16)):
            roles = ('native','tonic') if (block+(messages==4))%2==0 else ('tonic','native')
            for role in roles:
                depths = (8,16) if (block+(role=='tonic')+(messages==4))%2==0 else (16,8)
                for depth in depths:
                    yield block+1,role,messages,depth,8,0,16384 if mode!='counts' else (128,256)[block]
    if mode=='timing':
        for role in ('native','tonic'):
            for depth in (8,16):
                yield 5,role,4,depth,1,50,1

def put(path, obj):
    body = (json.dumps(obj,separators=(',',':'))+'\n').encode()
    path.write_bytes(gzip.compress(body,mtime=0) if path.suffix=='.gz' else body)

def get(path):
    raw=path.read_bytes()
    return json.loads(gzip.decompress(raw) if path.suffix=='.gz' else raw)

def cgroup():
    return {key:int(val) for key,val in (ln.split() for ln in Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines())}

def cpu(pid):
    stat=Path(f'/proc/{pid}/stat').read_text().rsplit(')',1)[1].split()
    return int(stat[11])+int(stat[12])

def runtime_ns(pid):
    tasks = Path(f'/proc/{pid}/task')
    return {tid.name: int((tid/'schedstat').read_text().split()[0]) for tid in tasks.iterdir()}

def client_cpu():
    r=resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime+r.ru_stime

def line(log, prefix, index, server):
    deadline=time.monotonic()+7
    while time.monotonic()<deadline:
        lines=[s[len(prefix):] for s in log.read_text().splitlines() if s.startswith(prefix)]
        if len(lines)>index: return lines[index]
        if server.poll() is not None: raise RuntimeError('server exited: '+log.read_text())
        time.sleep(.005)
    raise TimeoutError(prefix)

def snapshot(server, log, index):
    os.kill(server.pid,signal.SIGUSR1)
    alloc=json.loads(line(log,'ALLOCATIONS ',index,server))
    probe=json.loads(line(log,'PRODUCER_SENDS ',index,server))
    return alloc,probe

def run(binary,client,spec,mode):
    block,role,messages,depth,concurrency,gap,count=spec
    size=1009 if messages==4 else 244
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    common=['--codec=prost','--compression=identity','--req-bytes=1024',f'--resp-bytes={size}',
            '--payload-pattern=noise','--payload-seed=7']
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp)
        log,output=tmp/'server.stdout',tmp/'metrics.json'
        with log.open('w') as fd, sp.Popen(['taskset','-c','1',binary,'load-server','--port=0',
                f'--transport={role}',f'--reply-gap-ms={gap}',f'--response-channel-depth={depth}',*common],
                stdout=fd,env=env) as server:
            try:
                ready=dict(x.split('=',1) for x in line(log,'READY ',0,server).split())
                assert ready['transport']==role and ready['compression']=='identity'
                assert ready['payload_validation']=='full-body' and ready['payload_pattern']=='noise' and ready['payload_seed']=='7'
                assert ready['payload_request_bytes']=='1024' and ready['payload_response_bytes']==str(size)
                assert ready['response_channel_depth']==str(depth) and int(ready.get('reply_gap_ms',0))==gap
                before=snapshot(server,log,0) if mode=='counts' else None
                started_ns=time.time_ns()
                ticks0,client0,cg0=cpu(server.pid),client_cpu(),cgroup()
                run0=runtime_ns(server.pid)
                cmd=['taskset','-c','0',client,'load','--transport=native','--shape=server_stream',
                     f'--stream-msgs={messages}','--connections=1',f'--max-in-flight={concurrency}',
                     '--distribution=closed',f'--rpc-count={count}','--duration-secs=30','--first-response-latency',
                     f'--server_addr={ready["addr"]}',f'--output={output}',*common]
                user=sp.run(cmd,stdout=sp.PIPE,stderr=sp.STDOUT,text=True,timeout=45,env=env)
                ended_ns=time.time_ns()
                cg1=cgroup()
                ct=client_cpu()-client0
                ticks=cpu(server.pid)-ticks0
                run1=runtime_ns(server.pid)
                assert run0.keys()==run1.keys()
                server_ns=sum(run1[tid]-run0[tid] for tid in run0)
                metrics=json.loads(output.read_text())
                row=dict(spec=spec,ready=ready,client_exit=user.returncode,started_ns=started_ns,ended_ns=ended_ns,
                    counts={k:metrics[k] for k in (*GOOD,*BAD,'status_errors')})
                if mode!='counts':
                    extract=lambda field: {k:metrics[field][k] for k in ('p50_nanos','p99_nanos')}
                    row.update(duration_ns=metrics['duration_nanos'],first_ns=extract('first_response_latency_nanos'),
                         completion_ns=extract('e2e_latency_nanos'),client_cpu_seconds=round(ct,6),
                         server_ticks=ticks,server_run_ns=server_ns,server_threads=len(run0),cgroup={k:cg1[k]-cg0[k] for k in cg0})
                else:
                    after=snapshot(server,log,1)
                    row['server_requested']={k:after[0][k]-before[0][k] for k in ('allocations','requested_bytes')}
                    row['send_poll_counts']={k:after[1][k]-before[1][k] for k in after[1]}
                    row['client_requested']=next(json.loads(v[len('ALLOCATIONS '):]) for v in user.stdout.splitlines() if v.startswith('ALLOCATIONS '))
                return row
            finally:
                server.terminate()
                server.wait(timeout=4)

def verify(row,mode):
    block,role,messages,depth,concurrency,gap,count=row['spec']
    assert row['client_exit']==0 and all(row['counts'][k]==count for k in GOOD),row
    assert all(row['counts'][k]==0 for k in BAD) and row['counts']['status_errors']=={},row
    assert int(row['ready']['response_channel_depth'])==depth
    if gap:
        assert row['completion_ns']['p50_nanos']-row['first_ns']['p50_nanos']>gap*(messages-2)*1_000_000
    if mode=='counts':
        polls=row['send_poll_counts']
        assert polls['sends']==messages*count and 0<=polls['blocked_sends']<=polls['sends']
        assert polls['pending_polls']>=polls['blocked_sends']

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('mode',choices=('timing','counts','confirmation'))
    ap.add_argument('--binary',type=Path,required=True)
    ap.add_argument('--client',type=Path)
    ap.add_argument('--out',type=Path)
    a=ap.parse_args()
    binary=a.binary.resolve(strict=True)
    client=(a.client or binary).resolve(strict=True)
    out=a.out or Path(__file__).with_name(a.mode+'.json.gz')
    doc={'source':SOURCE,'mode':a.mode,'server_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),
         'client_sha256':hashlib.sha256(client.read_bytes()).hexdigest(),'logical_cpu_server':1,
         'logical_cpu_client':0,'clock_ticks_per_second':os.sysconf('SC_CLK_TCK'),'cells':[]}
    for spec in schedule(a.mode):
        row=run(binary,client,spec,a.mode)
        doc['cells'].append(row)
        put(out,doc)  # Retain failed-accounting cells before surfacing a failure.
        verify(row,a.mode)
        print(spec,flush=True)

if __name__=='__main__':
    main()
