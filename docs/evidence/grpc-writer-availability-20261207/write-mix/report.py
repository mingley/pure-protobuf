#!/usr/bin/env python3
"""Check recorded cells and aggregate actual write counts/bytes and sampled functions."""
from collections import Counter, defaultdict
from pathlib import Path
from packet_io import get
from writes import schedule as wire_schedule, summarize
from cpu_samples import schedule as cpu_schedule

def main():
    here = Path(__file__).resolve().parent
    w = get(here/'ordered-writes.json.gz')
    d = get(here/'profile.json.gz')
    assert w['source'] == d['source'] and w['base_sha256'] == d['binary_sha256']
    assert w['source'] == '84a79e840bca6f58665ed1d275e9dd1063036c75'
    assert w['base_sha256'] == 'e40217ef8a2fe980622173a8462bf8f6b8882b2905eff4af5aba985e1e22a77e'
    assert w['candidate_sha256'] == '36ebd802dbba725d71bb52a5c0bff81026c62acf38c07d717020c3a190185451'
    assert [tuple(c['spec']) for c in w['cells']] == list(wire_schedule())
    total = defaultdict(lambda:defaultdict(lambda:[0,0]))
    for c in w['cells']:
        _, role, msgs, conc, n, _ = c['spec']
        assert c['client']['successful_rpcs'] == c['client']['first_response_samples'] == n
        assert len(c['writes']) == c['wire']['writes']
        assert sum(sum(row[1:5]) for row in c['writes']) == c['wire']['sent_bytes']
        assert sum(row[5] for row in c['writes']) == c['wire']['sent_bytes']-c['wire']['peer_bytes']
        for label,pair in summarize(c['writes']).items():
            value = total[msgs,conc,role][label]
            value[0] += pair[0]
            value[1] += pair[1]
    for name,classes in sorted(total.items()):
        print('writes',name,dict(classes))
    assert [tuple(c['spec']) for c in d['cells']] == list(cpu_schedule())
    samples=defaultdict(Counter)
    switches=defaultdict(Counter)
    for c in d['cells']:
        _,role,msgs = c['spec']
        successes = c['client']['successful_rpcs']
        assert successes == c['client']['first_response_samples'] == 32768
        assert sum(c['functions'].values()) == sum(t['samples'] for t in c['threads'])
        assert all(k in d['symbols'] or k.startswith('@') for k in c['functions'])
        samples[role,msgs].update(c['functions'])
        switches[role,msgs].update({k:sum(t[k] for t in c['threads']) for k in ('voluntary','involuntary')})
    for name,counts in sorted(samples.items()):
        print('user IP samples',name,counts.total(),'switches',dict(switches[name]))
        for addr,count in counts.most_common(10):
            print(count,addr,d['symbols'].get(addr,addr))
if __name__=='__main__':
    main()
