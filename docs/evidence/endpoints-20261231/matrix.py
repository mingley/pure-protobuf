"""Paired throughput of client and server pairs, one process per endpoint.

matrix.py CLIENTBIN SERVERBIN BLOCKS SCALE CELLS PAIRS [mode=idle|srv1|cli1] [csv=FILE]
CELLS: shape:n:payload:inflight:conns:tls,...   PAIRS: name=ct/cc/st/sc[/serverbin[/clientbin]],...
first pair is the reference. mode=idle(2+2 cpus)|srv1 (server 1 cpu, client 3)|cli1 (client 1, server 3)"""
import csv,os,sys,runpy,tempfile,shutil,statistics as S
from types import SimpleNamespace as N
from pathlib import Path
R=Path(__file__).resolve().parents[3]; run=runpy.run_path(str(R/'scripts/grpc-load-smoke.py'))['run_cell']
cb,sb,blocks,scale,cells,pairs=sys.argv[1:7]; blocks=int(blocks);scale=float(scale)
kv=dict(a.split('=') for a in sys.argv[7:]); mode=kv.get('mode','idle')
P=[(p.split('=')[0],p.split('=')[1].split(':')) for p in pairs.split(',')]
tmp=Path(tempfile.mkdtemp())
out=None
if 'csv' in kv:
  new=not os.path.exists(kv['csv']); out=csv.writer(open(kv['csv'],'a'),lineterminator='\n')
  if new: out.writerow('mode,pair,client,client_codec,server,server_codec,shape,stream_messages,payload_bytes,in_flight,connections,tls,repeat,calls,rpc_s,server_us,client_us,p50_us,p99_us'.split(','))
for c in cells.split(','):
  sh,n,pb,inf,co,tls=c.split(':'); n,pb,inf,co=map(int,(n,pb,inf,co)); tls=tls=='1'
  base={'unary':40000,'server_stream':60000/(n+2),'client_stream':80000/(n+2),'bidi':40000/n,'bidi_pipelined':60000/(n+2)}[sh]
  if inf<4: base/=2.5
  if pb>=16384: base/=4
  calls=int(max(400,base*scale)); res={}
  for b in range(blocks):
    ps=P[b%len(P):]+P[:b%len(P)]
    if b%2: ps=ps[::-1]
    for name,p in ps:
      ct,cc,st,sc=p[0].split('/'); s=p[1] if len(p)>1 and p[1] else sb; cl=p[2] if len(p)>2 else cb
      cpus={'idle':[('0,1','2,3'),('2,3','0,1')],'srv1':[('0','1,2,3'),('3','0,1,2')],'cli1':[('1,2,3','0'),('0,1,2','3')]}[mode][(b//2)%2]
      cell=dict(shape=sh,stream_messages=n,payload_bytes=pb,in_flight=inf,connections=co,compression='identity',tls=tls,workers=len(cpus[0].split(',')) if mode!='srv1' else 2,noise=False,warmup_rpcs=64,direct_replies=False,first_response=False,repeat=b,server_cpus=cpus[0],client_cpus=cpus[1],client_workers=max(2,len(cpus[1].split(','))),pair=(ct,cc,st,sc))
      d=tmp/f'{c}{b}{name}'.replace(':','_')
      r=run(N(binary=Path(cl),rpc_count=calls,duration=60,allocation_counts=False),cell,d,server_binary=Path(s))
      if not r['passed']: print('FAIL',c,name,r.get('error'),flush=True); continue
      m=r['metrics'];l=m['e2e_latency_nanos']
      res.setdefault(name,{})[b]=(m['throughput_qps'],r['server_cpu_during_client_seconds']/calls*1e6,r['client_lifetime_cpu_seconds']/calls*1e6,l['p50_nanos']/1e3,l['p99_nanos']/1e3)
      if out: out.writerow([mode,name,ct,cc,st,sc,sh,n,pb,inf,co,int(tls),b,calls]+['%.1f'%x for x in res[name][b]])
  ref=res.get(P[0][0],{})
  for name,_ in P:
    v=res.get(name,{}); q=[v[b][0]/ref[b][0] for b in v if b in ref]
    if not q: continue
    md=[S.median(x[i] for x in v.values()) for i in range(5)]
    print(f'{c:32} {name:10} rps {md[0]:8.0f} srv {md[1]:7.1f}us cli {md[2]:7.1f}us p50 {md[3]:7.0f} p99 {md[4]:7.0f}  x{S.median(q):.3f} [{min(q):.2f}-{max(q):.2f}] {sum(x>1 for x in q)}/{len(q)}',flush=True)
shutil.rmtree(tmp)
