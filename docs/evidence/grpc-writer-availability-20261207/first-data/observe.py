#!/usr/bin/env python3
"""Capture first-response producer/drain state and the real H2 writer's own queue head."""
import argparse
from collections import Counter, defaultdict
import gzip
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shlex
import tempfile

SHA = '84a79e840bca6f58665ed1d275e9dd1063036c75'

def schedule():
    shapes = [(4,1), (16,1), (16,8), (4,8)]
    for count, order in ((32,shapes),(64,reversed(shapes))):
        for msgs, cap in order:
            yield msgs,cap,count,0,False
    for msgs in (4,16):
        yield msgs,1,1,50,False
    for msgs in (4,16):
        yield msgs,1,3,5,True

def bytes_to_counts(packed):
    return tuple(((packed >> n) & 255) - 1 for n in (0,8,16))

def analyze(c):
    msgs,cap,count,gap,slow = c['spec']
    report = c['client']
    for k in ('offered_rpcs','attempted_rpcs','dispatched_rpcs','completed_rpcs','successful_rpcs','first_response_samples'):
        assert report[k] == count, (k,report)
    for k in ('failed_rpcs','timeouts','queue_overflows','unfinished_rpcs','unstarted_rpcs'):
        assert report[k] == 0, (k,report)
    assert report['status_errors'] == {}
    if gap and count==1:
        assert report['service_ns'] - report['first_ns'] > gap * (msgs - 2) * 1_000_000
    if slow:
        assert report['first_ns'] >= 50_000_000
    by_stream=defaultdict(list)
    for index,line in enumerate(c['events'].splitlines()):
        kind,sid,n,own,free,minimum,pending,writes,stops,stage,final=line.split()
        by_stream[int(sid)].append((index,kind,int(n),own,int(free),int(minimum),int(pending),int(writes),int(stops),int(stage),int(final)))
    assert len(by_stream)==count
    epochs=defaultdict(list)
    for sid,seq in by_stream.items():
        for event in seq:
            epochs[event[7]].append((sid,event[1]))
    rows=[]
    for sid,seq in sorted(by_stream.items()):
        assert seq[0][1]=='H' and seq[-1][1]=='T' and all(r[1]=='D' for r in seq[1:-1])
        assert sum(r[2] for r in seq[1:-1])==4080
        h,d=seq[0:2]
        own=h[3]
        assert own in ('-','D') and d[7]>=h[7]
        at_h=bytes_to_counts(h[9])
        final=bytes_to_counts(h[10])
        depth,initial,received=final
        assert at_h[0]==depth and 0<=depth<=8
        assert 0<=initial<=msgs and 1<=received<=msgs
        assert initial==0 or received==initial
        assert at_h[1] in (-1,initial) and at_h[2] in (-1,received)
        assert at_h[2]==-1 or at_h[1]!=-1
        if own=='D': assert at_h[2]>=1
        rows.append(dict(sid=sid, own=own, depth=depth, initial=initial, received=received,
                         at_try=at_h[1],at_batch=at_h[2],room=(h[4]>=h[5] and h[6]==0),
                         next_is_first=(d[0]==h[0]+1),writes=d[7]-h[7],
                         other_in_epoch=any(i!=sid and k in ('D','T') for i,k in epochs[h[7]])))
    return rows

def summarize(rows):
    return { 'n':len(rows), 'own_DATA':sum(r['own']=='D' for r in rows),
            'room':sum(r['room'] for r in rows),'first_DATA_next':sum(r['next_is_first'] for r in rows),
            'ready_own_later_write':sum(r['own']=='D' and r['room'] and r['writes']>0 for r in rows),
            'empty_own_later_write':sum(r['own']=='-' and r['writes']>0 for r in rows),
            'write_before_first':sum(r['writes']>0 for r in rows),
            'other_data_or_trailer_in_header_epoch':sum(r['other_in_epoch'] for r in rows),
            'pre_submit_depth':dict(Counter(r['depth'] for r in rows)),
            'drain_nonblocking_first':dict(Counter(r['initial'] for r in rows)),
            'first_batch':dict(Counter(r['received'] for r in rows)),
            'no_try_at_H':sum(r['at_try']<0 for r in rows),
            'batch_marked_at_H':sum(r['at_batch']>=1 for r in rows),
            'no_DATA_but_batch_marked':sum(r['own']=='-' and r['at_batch']>=1 for r in rows),
            'no_DATA_no_batch_mark':sum(r['own']=='-' and r['at_batch']<1 for r in rows) }

def executable(path, binary, cpu, slow=False):
    var='export PBRS_PROBE_SLOW_FIRST=1\n' if slow else 'unset PBRS_PROBE_SLOW_FIRST\n'
    path.write_text('#!/bin/sh\n'+var+'exec taskset -c '+str(cpu)+' '+shlex.quote(str(binary))+' "$@"\n')
    path.chmod(0o700)

def check(doc):
    assert doc['source']==SHA and [tuple(c['spec']) for c in doc['cells']]==list(schedule())
    groups=defaultdict(list)
    for cell in doc['cells']:
        msgs,cap,n,gap,slow=cell['spec']
        rows=analyze(cell)
        groups[msgs,cap,gap,slow].extend(rows)
    for k,v in sorted(groups.items()):
        print(k,json.dumps(summarize(v),separators=(',',':')))

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--repo',type=Path)
    ap.add_argument('--client',type=Path)
    ap.add_argument('--server',type=Path)
    ap.add_argument('--check',action='store_true')
    ap.add_argument('--out',type=Path,default=Path(__file__).with_name('cells.json.gz'))
    args=ap.parse_args()
    if args.check:
        return check(json.loads(gzip.decompress(args.out.read_bytes())))
    module=args.repo/'docs/evidence/grpc-writer-availability-20261207/screen.py'
    spec=importlib.util.spec_from_file_location('writer_capture',module)
    harness=importlib.util.module_from_spec(spec);spec.loader.exec_module(harness)
    client=args.client.resolve(strict=True);server=args.server.resolve(strict=True)
    doc={'source':SHA,'client_sha256':hashlib.sha256(client.read_bytes()).hexdigest(),
         'server_sha256':hashlib.sha256(server.read_bytes()).hexdigest(),'cells':[]}
    with tempfile.TemporaryDirectory() as td:
        td=Path(td)
        executable(td/'client',client,0)
        for pair in schedule():
            msgs,cap,count,gap,slow=pair
            executable(td/'server',server,1,slow)
            cell=harness.run(str(td/'client'),str(td/'server'),(msgs,cap,count,gap))
            cell['spec']=pair
            analyze(cell)
            doc['cells'].append(cell)
            args.out.write_bytes(gzip.compress((json.dumps(doc,separators=(',',':'))+'\n').encode(),mtime=0))
    check(doc)
if __name__=='__main__':
    main()
