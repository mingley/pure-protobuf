"""Swap server builds under a fixed Tonic client.

usage: compare.py {idle|saturated} CLIENT BLOCKS SCALE SHAPE:N,... NAME=TRANSPORT:BINARY ...

idle gives each endpoint two CPUs and eight calls in flight on one connection.
saturated gives the server one CPU and the client three, with 64 calls in
flight on four connections. Ratios are paired by block with the first server.
The IF, PB and CODEC variables override calls in flight, payload bytes and codec.
"""
import os,sys,runpy,tempfile,statistics as S,shutil
from types import SimpleNamespace as N
from pathlib import Path
R=Path(__file__).resolve().parents[3]; run=runpy.run_path(str(R/'scripts/grpc-load-smoke.py'))['run_cell']
mode,client=sys.argv[1:3]; codec=os.environ.get('CODEC','prost'); blocks,scale=int(sys.argv[3]),float(sys.argv[4]); SAT={'idle':False,'saturated':True}[mode]
cells=[(c.split(':')[0],int(c.split(':')[1])) for c in sys.argv[5].split(',')]
srv={a.split('=')[0]:a.split('=')[1].split(':') for a in sys.argv[6:]}
res={}
tmp=Path(tempfile.mkdtemp())
for sh,n in cells:
  calls=int(scale*{('unary',1):30000,('server_stream',2):24000,('server_stream',4):20000,('server_stream',8):16000,('client_stream',8):16000,('bidi',8):5000}.get((sh,n),3000))
  for b in range(blocks):
    names=list(srv)[b//2%len(srv):]+list(srv)[:b//2%len(srv)]
    if b%2: names.reverse()
    for s in names:
      t,binp=srv[s]; side=(b//2)%2; cp=[('0','1,2,3'),('3','0,1,2')][side] if SAT else [('0,1','2,3'),('2,3','0,1')][side]
      first=sh=='server_stream'
      cell=dict(shape=sh,stream_messages=n,payload_bytes=int(os.environ.get('PB','1024')),in_flight=int(os.environ.get('IF',64 if SAT else 8)),connections=4 if SAT else 1,compression='identity',tls=False,workers=2,noise=False,warmup_rpcs=64,direct_replies=False,first_response=first,repeat=b,server_cpus=cp[0],client_cpus=cp[1],client_workers=3 if SAT else 2,pair=('tonic','prost',t,codec))
      d=tmp/f'{sh}{n}{b}{s}'
      r=run(N(binary=Path(client),rpc_count=calls,duration=60,allocation_counts=False),cell,d,server_binary=Path(binp))
      assert r['passed'],r.get('error')
      m=r['metrics']; res.setdefault((sh,n),{}).setdefault(s,[]).append((m['throughput_qps'],r['server_cpu_during_client_seconds']/calls*1e6,m['e2e_latency_nanos']['p50_nanos']/1e3,m['e2e_latency_nanos']['p99_nanos']/1e3,m['first_response_latency_nanos']['p50_nanos']/1e3 if first else 0,r['server_cpu_during_client_seconds']/(calls/m['throughput_qps']),r['client_lifetime_cpu_seconds']/(calls/m['throughput_qps']),(lambda a,b:(b['system_ticks']-a['system_ticks'])/max(1,b['system_ticks']-a['system_ticks']+b['user_ticks']-a['user_ticks']))(r['server_cpu_before'],r['resource_samples'][-1]['server'])))
  ref=list(srv)[0]
  for s,v in res[(sh,n)].items():
    q=[a[0]/b[0] for a,b in zip(v,res[(sh,n)][ref])]
    print(sh,n,s,'rps %.0f cpu_us %.1f p50 %.0f p99 %.0f first50 %.0f util s%.2f c%.2f sys%.2f'%tuple(S.median(x[i] for x in v) for i in range(8)),'vs %s %.3f [%.2f-%.2f] wins %d/%d'%(ref,S.median(q),min(q),max(q),sum(x>1 for x in q),len(q)),flush=True)
shutil.rmtree(tmp)
