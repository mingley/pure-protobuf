#!/usr/bin/env python3
"""Compare an isolated native writer scheduling candidate and its exact source base."""
import argparse
from collections import Counter
from pathlib import Path
import hashlib
import json
import os
import re
import resource
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import time

GOOD = ('offered_rpcs','dispatched_rpcs','attempted_rpcs','completed_rpcs','successful_rpcs','first_response_samples')
BAD = ('failed_rpcs','timeouts','queue_overflows','unfinished_rpcs','unstarted_rpcs')
def digest(data):
    return hashlib.sha256(data).hexdigest()
def cpu_stat():
    return dict((k,int(v)) for k,v in [line.split() for line in Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines()])
def ticks(pid):
    fields=Path(f'/proc/{pid}/stat').read_text().rsplit(')',1)[1].split()
    return int(fields[11])+int(fields[12])
def client_secs():
    r=resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime+r.ru_stime
def tests(mode):
    population=[(4,1),(16,1),(16,8),(4,8)]
    for block in range(2 if mode=='wire' else 4):
        classes=population if block%2==0 else population[::-1]
        for msgs,conc in classes:
            j=population.index((msgs,conc))
            endpoints=['base','candidate'] if (block+j)%2==0 else ['candidate','base']
            if mode=='timing':
                # Same clean client and Prost codec; rotate unmodified Tonic reference between positions.
                endpoints.insert((block+j)%3,'tonic')
            for endpoint in endpoints:
                yield block+1,endpoint,msgs,conc,(32,64)[block] if mode=='wire' else (2048 if conc==1 else 8192),0
    if mode=='wire':
        for size in [4,16]:
            for endpoint in ['base','candidate']:
                yield 3,endpoint,size,1,1,50
def capture(client,server,spec,mode,decoder):
    block,name,msgs,c,n,gap=spec
    size=1009 if msgs==4 else 244
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    common=['--codec=prost','--compression=identity','--payload-pattern=noise','--payload-seed=7','--req-bytes=1024',f'--resp-bytes={size}']
    with tempfile.TemporaryDirectory() as td:
        td=Path(td); s_trace=td/'server.trace';c_trace=td/'client.trace'; ready=td/'ready';out=td/'rpc.json'
        server_args=[str(server),'load-server','--port=0','--transport='+('tonic' if name=='tonic' else 'native'),f'--reply-gap-ms={gap}',*common]
        s_cmd=['taskset','-c','1',*server_args]
        c_prefix=['taskset','-c','0']
        if mode=='wire':
            trace=['strace','-f','-qq','-yy','-xx','-v','-s','131072','-e']
            s_cmd=trace+['trace=accept,accept4,write,writev,sendto,sendmsg,sendmmsg','-o',str(s_trace)]+s_cmd
            c_prefix=trace+['trace=recvfrom','-o',str(c_trace)]+c_prefix
        with ready.open('w') as f, sp.Popen(s_cmd,env=env,stdout=f,start_new_session=True) as srv:
            try:
                deadline=time.monotonic()+8
                line=''
                while not (line:=ready.read_text()).startswith('READY '):
                    if srv.poll()!=None or time.monotonic()>deadline:raise ValueError(f'no ready {spec}')
                    time.sleep(.01)
                conf=dict(v.split('=',1) for v in line.split()[1:])
                assert conf['payload_validation']=='full-body' and conf['payload_pattern']=='noise' and conf['payload_response_bytes']==str(size)
                assert conf['compression']=='identity' and int(conf.get('reply_gap_ms',0))==gap
                pid=(int(sp.check_output(['ps','-o','pid=','--ppid',str(srv.pid)]).strip()) if mode=='wire' else srv.pid)
                cmd=c_prefix+[str(client),'load','--transport=native','--shape=server_stream',f'--stream-msgs={msgs}','--connections=1',f'--max-in-flight={c}',
                              '--distribution=closed',f'--rpc-count={n}','--duration-secs=30','--first-response-latency',*common,
                              f'--server_addr={conf["addr"]}',f'--output={out}']
                t0=ticks(pid); cc0=client_secs();cpu0=cpu_stat()
                p=sp.run(cmd,env=env,stdout=sp.DEVNULL,check=False,timeout=45)
                cpu1=cpu_stat(); cc=client_secs()-cc0; st=ticks(pid)-t0
                m=json.loads(out.read_text())
                assert p.returncode==0 and all(m[k]==n for k in GOOD) and all(m[k]==0 for k in BAD) and m['status_errors']=={},(spec,m)
                assert m['payload_validation']=='full-body' and m['payload_seed']==7 and m['payload_response_bytes']==size
                row={'spec':spec,'client':{k:m[k] for k in (*GOOD,*BAD,'status_errors')}}
                if mode=='timing' or gap:
                    row.update(first_ns={k:m['first_response_latency_nanos'][k] for k in ('p50_nanos','p99_nanos')},
                               e2e_ns={k:m['e2e_latency_nanos'][k] for k in ('p50_nanos','p99_nanos')},
                               duration_ns=m['duration_nanos'],server_cpu_ticks=st,client_cpu_seconds=round(cc,6),
                               cgroup_delta={k:cpu1[k]-cpu0[k] for k in cpu0})
                if gap:
                    assert m['service_latency_nanos']['p50_nanos']-row['first_ns']['p50_nanos']>gap*(msgs-2)*1e6
            finally:
                if srv.poll() is None:
                    if mode=='wire' and 'pid' in locals():
                        os.kill(pid,signal.SIGTERM)
                    else: os.killpg(srv.pid,signal.SIGTERM)
                    try: srv.wait(timeout=3)
                    except sp.TimeoutExpired:
                        os.killpg(srv.pid,signal.SIGKILL);srv.wait()
        if mode=='wire':
            parser,h2=decoder
            wire,peer,writes,frames=h2.verified_stream(parser.syscall_records(s_trace),parser.syscall_records(c_trace),n)
            ids=lambda i:int.from_bytes(wire[i+5:i+9],'big')&0x7fffffff
            totals=Counter()
            same=headeronly=other=split=0
            for lo,hi,kind in frames:
                if kind=='DATA':totals[ids(lo)]+=hi-lo-9
                if kind!='trailing_HEADERS':continue
                group=next(((a,b) for a,b,_ in writes if a<=lo and hi<=b and b<=len(peer)),None)
                if not group:split+=1;continue
                a,b=group
                touched=[(kind2,ids(lo2)) for lo2,hi2,kind2 in frames if hi2>a and lo2<b]
                if ('DATA',ids(lo)) in touched:same+=1
                elif all(x[0] in ('trailing_HEADERS','initial_HEADERS') for x in touched):headeronly+=1
                else:other+=1
            assert len(totals)==n and all(v==4080 for v in totals.values()) and same+headeronly+other+split==n
            row['wire']={'writes':len(writes),'data_frames':sum(k=='DATA' for _,_,k in frames),'same_stream_data':same,
                         'headers_only':headeronly,'other':other,'split_or_unverified_write':split,'sent_sha256':digest(wire),
                         'peer_sha256':digest(peer),'sent_bytes':len(wire),'peer_bytes':len(peer)}
        return row
def main():
    ap=argparse.ArgumentParser(__doc__)
    ap.add_argument('mode',choices=['wire','timing']);ap.add_argument('--base',type=Path,required=True);ap.add_argument('--candidate',type=Path,required=True)
    ap.add_argument('--repo',type=Path,required=True);ap.add_argument('--out',type=Path,required=True)
    args=ap.parse_args()
    sys.path.insert(0,str(args.repo/'docs/evidence/grpc-stream-shapes-20261203'))
    import fd_writes,h2_frames
    base=args.base.resolve();candidate=args.candidate.resolve()
    doc={'source':'84a79e840bca6f58665ed1d275e9dd1063036c75','mode':args.mode,'base_sha256':digest(base.read_bytes()),'candidate_sha256':digest(candidate.read_bytes()),'cpu_client':0,'cpu_server':1,'clk_tck':os.sysconf('SC_CLK_TCK'),'cells':[]}
    for spec in tests(args.mode):
        row=capture(base,candidate if spec[1]=='candidate' else base,spec,args.mode,(fd_writes,h2_frames))
        doc['cells'].append(row)
        args.out.write_text(json.dumps(doc,indent=1)+'\n')
        print(spec,row.get('wire',{}),flush=True)
if __name__=='__main__':main()
