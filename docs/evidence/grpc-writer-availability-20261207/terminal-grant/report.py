#!/usr/bin/env python3
"""Verify fixed populations and print per-cell wire and paired shipping timing summaries."""
import json
from pathlib import Path
from statistics import median
from collections import defaultdict
from screen import tests, GOOD, BAD

def load(mode):
    doc=json.loads(Path(__file__).with_name(mode+'.json').read_text())
    assert [tuple(c['spec']) for c in doc['cells']]==list(tests(mode))
    for row in doc['cells']:
        _,_,_,_,n,_=row['spec']
        assert all(row['client'][k]==n for k in GOOD) and all(row['client'][k]==0 for k in BAD)
    return doc
def timings(r,hz):
    count=r['spec'][4]
    return {'qps':count*1e9/r['duration_ns'],'server_us':r['server_cpu_ticks']/hz*1e6/count,
            'client_us':r['client_cpu_seconds']*1e6/count,'first_p99_us':r['first_ns']['p99_nanos']/1000,
            'p50_us':r['e2e_ns']['p50_nanos']/1000,'p99_us':r['e2e_ns']['p99_nanos']/1000}
def main():
    wire=load('wire')
    for row in wire['cells']:
        w=row['wire']; n=row['spec'][4]
        assert w['same_stream_data']+w['headers_only']+w['other']+w['split_or_unverified_write']==n
        print('wire',row['spec'],'own trailer with DATA',w['same_stream_data'],'writes',w['writes'],'data frames',w['data_frames'])
    doc=load('timing')
    assert doc['base_sha256']==wire['base_sha256'] and doc['candidate_sha256']==wire['candidate_sha256']
    groups=defaultdict(lambda:defaultdict(dict))
    for r in doc['cells']:
        block,server,m,c,_,_=r['spec']
        groups[m,c][server][block]=timings(r,doc['clk_tck'])
    for pop,servers in sorted(groups.items()):
        for key in next(iter(servers['base'].values())):
            v=[(servers['candidate'][b][key]/servers['base'][b][key]-1)*100 for b in range(1,5)]
            print(pop,key,'base/candidate/Tonic medians',*(round(median(x[key] for x in servers[s].values()),2) for s in ('base','candidate','tonic')),
                  'paired delta (%)',list(map(lambda x:round(x,2),v)), 'median',round(median(v),2))
if __name__=='__main__':main()
