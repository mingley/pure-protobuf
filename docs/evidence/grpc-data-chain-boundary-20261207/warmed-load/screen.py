"""Probe the four-reply 4 KiB writer threshold over one warmed loopback connection."""
import argparse
from collections import Counter
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess as sp
import sys
import tempfile
import time

SERVER_SOURCE = 'e756bdd1db8279024507901708d4dd288c5f18c7'
CLIENT_SOURCE = 'ed631498399144cceff581e0c3112f9faa493771'
INSPECTED = 'c952272e4878541027c279e0a6845b0cd8f5083b'
GOOD = ('offered_rpcs', 'dispatched_rpcs', 'completed_rpcs', 'successful_rpcs', 'attempted_rpcs', 'first_response_samples')
BAD = ('failed_rpcs', 'unfinished_rpcs', 'unstarted_rpcs', 'timeouts', 'queue_overflows')
HASHES = {'client':'482c0d5b73441f492f48f4beb2af59de90216a0b03315eccb9a2d61d0ac93d0e',
          'server':'358c388389cc33c699ae4cb6b34039b1e17f580c9f7d6107dd97c7ffe1462a44',
          'counted':'367183d25563317a91941980b8b7331e0c6f3d2742efc2ee1198bdecbc2c0154'}

def schedule(mode, rate):
    for b in range({'timing':3,'counts':2,'wire':1}[mode]):
        order=[1012,1013,1014]
        order=order[b:]+order[:b]
        for i,size in enumerate(order):
            roles=['native','tonic'] if (i+b)%2==0 else ['tonic','native']
            counts={'timing':([64,128] if rate==256 else [512,1024]), 'counts':[128,256], 'wire':[24]}[mode]
            for j,role in enumerate(roles):
                for n in (counts if (i+j+b)%2==0 else counts[::-1]):
                    yield b+1, role, size, n

def wire_counts(repo, serverlog, clientlog, n, size):
    sys.path.insert(0,str(repo/'docs/evidence/grpc-stream-shapes-20261203'))
    import fd_writes, h2_frames
    def normalize(records):
        for name,args,nbytes in records:
            if name=='writev':
                args=re.sub(r'(\], [0-9]+)\s+\)(?=\s+=)',r'\1)',args,count=1)
            yield name,args,nbytes
    server=list(normalize(fd_writes.syscall_records(serverlog)))
    assert sum(1 for name,args,rv in server if name in ('accept','accept4') and rv>=0)==1
    buf,peer,writes,frames=h2_frames.verified_stream(server,fd_writes.syscall_records(clientlog),n)
    ranges={}
    totals=Counter()
    lengths=Counter()
    shared=0
    for lo,hi,label in frames:
        sid=int.from_bytes(buf[lo+5:lo+9],'big')&0x7fffffff
        if label=='DATA':
            ranges.setdefault(sid,[]).append((lo,hi))
            totals[sid]+=hi-lo-9
            lengths[hi-lo-9]+=1
        elif label=='trailing_HEADERS':
            if any(a<=lo and hi<=z<=len(peer) and any(x<z and a<y for x,y in ranges[sid])
                   for a,z,_ in writes):
                shared+=1
    assert len(totals)==n and set(totals.values())=={4*(size+11)}
    return {'calls':n,'accepted_connections':1,'own_trailer_shared':shared,'writes':len(writes),
            'payload_lengths':lengths,'received_sha256':hashlib.sha256(peer).hexdigest(),
            'received_bytes':len(peer)}

def run(d, mode, spec, obs):
    b,role,size,n=spec
    warm=32 if mode!='wire' else 8
    common=['--codec=prost','--compression=identity','--req-bytes=1024',f'--resp-bytes={size}',
            '--payload-pattern=noise','--payload-seed=7']
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    server=d.counted if mode=='counts' else d.server
    with tempfile.TemporaryDirectory() as temp:
        p=Path(temp)
        log=p/'server.log'
        out=p/'client.json'
        sc=['taskset','-c','4',str(server),'load-server','--port=0',f'--transport={role}',
            '--response-channel-depth=8',*common]
        cc=['taskset','-c','2',str(d.client),'load','--transport=native','--shape=server_stream',
            '--stream-msgs=4','--connections=1','--max-in-flight=8','--first-response-latency',
            '--distribution=constant',f'--rate={d.rate}','--duration-secs=5',f'--warmup-rpcs={warm}',
            f'--rpc-count={n}',f'--output={out}',*common]
        if mode=='wire':
            trace=['strace','-f','-qq','-yy','-xx','-v','-s','131072','-e']
            sc=trace+['trace=accept,accept4,write,writev,sendto,sendmsg,sendmmsg','-o',str(p/'strace')]+sc
            cc=trace+['trace=recvfrom','-o',str(p/'ctrace')]+cc
        with log.open('w') as f, sp.Popen(sc,env=env,stdout=f,start_new_session=True) as srv:
            try:
                ready=dict(a.split('=',1) for a in obs.line(log,'READY ',0,srv).split())
                assert ready['transport']==role and ready['response_channel_depth']=='8'
                assert ready['payload_validation']=='full-body' and ready['payload_response_bytes']==str(size)
                ca=obs.snapshot(srv,log,0) if mode=='counts' else None
                start=time.time_ns()
                if mode=='timing':
                    t0=obs.runtime_ns(srv.pid)
                    cl0=obs.client_cpu()
                    cg0=obs.cgroup()
                result=sp.run(cc+['--server_addr='+ready['addr']],env=env,capture_output=True,text=True,timeout=15)
                end=time.time_ns()
                m=json.loads(out.read_bytes()) if out.exists() else {}
                row={'spec':spec,'warmup':m.get('warmup_successful_rpcs'),'start':start,'end':end,'exit':result.returncode,
                     'counts':{k:m.get(k) for k in (*GOOD,*BAD,'status_errors')}}
                if mode=='timing':
                    t1=obs.runtime_ns(srv.pid)
                    cg1=obs.cgroup()
                    assert t0.keys()==t1.keys()
                    row.update(server_cpu_ns=sum(t1[k]-t0[k] for k in t0),
                               client_cpu_ns=round((obs.client_cpu()-cl0)*1e9),
                               duration_ns=m.get('duration_nanos'),throttle_us=cg1['throttled_usec']-cg0['throttled_usec'])
                    row['latency_ns']={}
                    for title in ('scheduling_lag','first_response_latency','service_latency','e2e_latency'):
                        metric=m.get(title+'_nanos') or {}
                        row['latency_ns'][title]=[metric.get('p50',metric.get('p50_nanos')),metric.get('p99',metric.get('p99_nanos'))]
                elif mode=='counts':
                    cb=obs.snapshot(srv,log,1)
                    row['server_alloc']={k:cb[0][k]-ca[0][k] for k in ('allocations','requested_bytes')}
                    row['producer']={k:cb[1][k]-ca[1][k] for k in cb[1]}
                row['ok']=(result.returncode==0 and row['warmup']==warm and all(m.get(k)==n for k in GOOD)
                           and all(m.get(k)==0 for k in BAD) and m.get('status_errors')=={})
                if not row['ok']:row['error']=(result.stdout+result.stderr)[-700:]
            finally:
                if mode=='wire':
                    # Give strace time to finish recording the last accepted socket write.
                    child=int(sp.check_output(['ps','-o','pid=','--ppid',str(srv.pid)]))
                    os.kill(child,signal.SIGTERM)
                else:srv.terminate()
                srv.wait(timeout=5)
        if mode == 'wire' and row['ok']:
            row['wire']=wire_counts(d.repo,p/'strace',p/'ctrace',warm+n,size)
        return row

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for flag in ('repo','server','counted','client','output'):
        parser.add_argument('--'+flag,type=Path,required=True)
    parser.add_argument('--rate',choices=(256,2048),type=int,default=2048)
    parser.add_argument('mode',choices=['timing','counts','wire'])
    d=parser.parse_args()
    code=d.repo/'docs/evidence/grpc-response-channel-depth-20261207/screen.py'
    import runpy,types
    obs=types.SimpleNamespace(**runpy.run_path(str(code)))
    digests={k:hashlib.sha256(getattr(d,k).read_bytes()).hexdigest() for k in HASHES}
    data={'binaries':digests,'rate':d.rate,'reference_server_base':SERVER_SOURCE,'reference_client_base':CLIENT_SOURCE,'source_inspected':INSPECTED,
          'server_cpu':4,'client_cpu':2,'mode':d.mode,'cells':[]}
    for spec in schedule(d.mode,d.rate):
        row=run(d,d.mode,spec,obs)
        data['cells'].append(row)
        d.output.write_bytes(gzip.compress(json.dumps(data,separators=(',',':')).encode(),mtime=0))
        print(spec,row['ok'],flush=True)

if __name__=='__main__':main()
