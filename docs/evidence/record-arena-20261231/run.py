import subprocess,json,os,statistics as st
import sys
# run.py DIR: DIR holds current, codec-plain and codec.pb from ../native-records-20261231/replay.sh,
# the .wire files its compare.py writes, and m1.so to m4.so built from sim.c with -DMODE=1 to 4.
R=sys.argv[1].rstrip('/')+'/'
def t(c,codec,op,lib,n):
    a=[c,codec,op,str(n),'3'] if codec!='upb' else [c,op,str(n),'3',R+'codec.pb',R+c+'.wire']
    exe=R+'current' if codec!='upb' else R+'codec-plain'
    env={**os.environ}
    if lib: env['LD_PRELOAD']=f'{R}{lib}.so'
    o=json.loads(subprocess.run(['codec',*a],executable=exe,capture_output=True,text=True,env=env).stdout)
    return min(s['cpu_ns']/s['iterations'] for s in o['samples'])
os.sched_setaffinity(0,{max(os.sched_getaffinity(0))})
for c,op,n in(('orders_128','parse_owned',300),('orders_128','read_all',300),('orders_8','parse_owned',4000),('rpc_mixed','parse_owned',30000),('rpc_mixed','build',30000)):
    v={}
    for i in range(8):
        for k in [('pbrs',''),('pbrs','m1'),('pbrs','m2'),('pbrs','m3'),('pbrs','m4'),('upb','')]:
            v.setdefault(k,[]).append(t(c,k[0],op,k[1],n))
    b=v[('pbrs','')]
    print(c,op,' '.join(f"{k[0]}{'/'+k[1] if k[1] else ''}={st.median(x):.0f}({st.median(p/q for p,q in zip(b,x)):.2f}x)" for k,x in v.items()),flush=True)
