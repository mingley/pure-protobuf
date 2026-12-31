#!/usr/bin/env python3
"""compare.py BEFORE AFTER OPS CASES BLOCKS [OUT.CSV]

Paired medians of BEFORE and AFTER against Prost, which runs from AFTER.
CASES is all, small or a comma-separated list."""
import sys,os,json,random,subprocess,csv
from statistics import median
A,B,ops,cases,blocks=sys.argv[1:6];blocks=int(blocks)
ALL="""empty scalars name_3 name_23 name_31 name_80 blob_8 blob_4kib blob_1mib envelope nested_2 nested_8 nested_64 rpc_sparse rpc_sparse_path rpc_mixed tags_4 tags_64 tags_1024 chunks_4 chunks_64 chunks_1024 page_4 page_64 page_1024 orders_8 orders_128 fixed32_8 fixed32_256 fixed32_1mib fixed32_5mib fixed64_8 fixed64_256 fixed64_1mib fixed64_5mib double_1mib""".split()
SM="rpc_sparse rpc_mixed tags_4 chunks_4 chunks_64 chunks_1024 page_4 fixed32_8 fixed64_8".split()
cs={"all":ALL,"small":SM}.get(cases) or cases.split(",")
os.sched_setaffinity(0,{3}); rng=random.Random(7)
def probe(bin,codec,c,op,it,s=2):
    p=subprocess.run(["codec",c,codec,op,str(it),str(s)],executable=bin,capture_output=True,text=True)
    if p.returncode:
        if "no build operation" in p.stderr: return None
        raise SystemExit(p.stderr)
    r=json.loads(p.stdout)["samples"]
    return min(x["cpu_ns"] for x in r)/it
out=csv.writer(open(sys.argv[6],"a")) if len(sys.argv)>6 else None
tms=float(os.environ.get("MS","10"))
print(f"{'case':16}{'op':12}{'A':>10}{'B':>10}{'prost':>10} {'A/B':>6} {'prost/B':>7}")
for c in cs:
    for op in ops.split(","):
        t=probe(B,"pbrs",c,op,3 if "mib" in c else 50,1)
        if t is None: continue
        it=max(3,int(tms*1e6/max(t,20)))
        d={"A":[],"B":[],"P":[]}
        for b in range(blocks):
            o=["A","B","P"];rng.shuffle(o)
            for r in o: d[r].append(probe(A if r=="A" else B,os.environ.get("PEER","prost") if r=="P" else "pbrs",c,op,it))
            if out:
                for r in o: out.writerow((b,c,op,{"A":"before","B":"pbrs","P":"prost"}[r],it,f"{d[r][-1]*it:.0f}"))
        m={k:median(v) for k,v in d.items()}
        print(f"{c:16}{op:12}{m['A']:10.1f}{m['B']:10.1f}{m['P']:10.1f} {median(a/b for a,b in zip(d['A'],d['B'])):6.2f} {median(a/b for a,b in zip(d['P'],d['B'])):7.2f}",flush=True)
