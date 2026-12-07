#!/usr/bin/env python3
"""Validate cells and print endpoint/depth medians and within-block percent changes."""
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median
from screen import BAD, GOOD, get, schedule, verify

def load(mode):
    d=get(Path(__file__).with_name(mode+'.json.gz'))
    assert [tuple(c['spec']) for c in d['cells']]==list(schedule(mode))
    for c in d['cells']:verify(c,mode)
    return d

def report_wire(shipping_sha):
    doc = get(Path(__file__).with_name('wire.json.gz'))
    assert doc['binary_sha256'] == shipping_sha
    by_case = defaultdict(Counter)
    expected = {(b, role, m, depth) for b in (1, 2) for role in ('native', 'tonic')
                for m in (4, 16) for depth in (8, 16)}
    for cell in doc['cells']:
        b, role, m, c, n, gap = cell['spec']
        key = role, m, cell['depth']
        expected.remove((b, *key))
        assert (c, n, gap) == (8, 32 * b, 0)
        assert all(cell['client'][k] == n for k in GOOD)
        assert all(cell['client'][k] == 0 for k in BAD)
        assert cell['client']['status_errors'] == {}
        wire = cell['wire']
        assert wire['data_frames'] >= n and wire['sent_bytes'] >= wire['peer_bytes'] >= n * 4080
        classified = ('same_stream_data', 'headers_only', 'other', 'split_or_unverified_write')
        assert sum(wire[k] for k in classified) == n
        if wire['sent_bytes'] == wire['peer_bytes']:
            assert wire['sent_sha256'] == wire['peer_sha256']
        by_case[key].update({k: wire[k] for k in ('data_frames', 'writes', *classified)})
    assert not expected
    for key, totals in sorted(by_case.items()):
        print('wire', *key, dict(totals))

def main():
    td,cd=load('timing'),load('counts')
    assert td['source']==cd['source'] and td['server_sha256']!=cd['server_sha256']
    assert td['server_sha256']==td['client_sha256'] and cd['server_sha256']==cd['client_sha256']
    confirmation = load('confirmation')
    assert confirmation['client_sha256'] == confirmation['server_sha256'] == td['server_sha256']
    assert confirmation['source'] == td['source']
    assert all(c['started_ns'] < c['ended_ns'] for c in confirmation['cells'])
    report_wire(td['server_sha256'])
    for mode,d in [('timing',td),('counts',cd),('confirmation',confirmation)]:
        print('screen', mode)
        groups=defaultdict(lambda: defaultdict(dict))
        for r in d['cells']:
            block,peer,m,depth,cap,gap,n=r['spec']
            if gap:
                print('paced control', peer,depth,r['first_ns']['p50_nanos'],r['completion_ns']['p50_nanos'])
                continue
            if mode!='counts':
                metrics={'rpc/s':n*1e9/r['duration_ns'],'first p99 us':r['first_ns']['p99_nanos']/1000,
                         'completion p50 us':r['completion_ns']['p50_nanos']/1000,'completion p99 us':r['completion_ns']['p99_nanos']/1000,
                         'server CPU us/RPC':r['server_run_ns']/1000/n,
                         'client CPU us/RPC':r['client_cpu_seconds']*1e6/n}
            else:
                metrics={'server alloc/RPC':r['server_requested']['allocations']/n,
                         'server bytes/RPC':r['server_requested']['requested_bytes']/n,
                         'client alloc/RPC':r['client_requested']['allocations']/n,
                         'client bytes/RPC':r['client_requested']['requested_bytes']/n,
                         'pending sends/RPC':r['send_poll_counts']['blocked_sends']/n,
                         'pending polls/RPC':r['send_poll_counts']['pending_polls']/n}
            groups[peer,m][depth][block]=metrics
        for (peer,m),depths in sorted(groups.items()):
            for k in depths[8][1]:
                x=[depths[8][b][k] for b in sorted(depths[8])]
                y=[depths[16][b][k] for b in sorted(depths[8])]
                pct=[(b/a-1)*100 for a,b in zip(x,y) if a]
                print(peer,m,k,'medians',round(median(x),2),round(median(y),2),
                      'paired delta (%)',round(median(pct),2) if pct else None, 'blocks',[round(z,1) for z in pct])
if __name__=='__main__':
    main()
