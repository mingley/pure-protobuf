"""Validate the fixed payload and publish every outcome and paired cost."""
import argparse
from collections import defaultdict
import gzip
import json
from pathlib import Path

from screen import schedule

RECORDED = {
    'server':'377723bddaf17d767616f095d9253d497a1f549c669fafa798ce9b6c71ccb840',
    'tonic':'358c388389cc33c699ae4cb6b34039b1e17f580c9f7d6107dd97c7ffe1462a44',
    'client':'482c0d5b73441f492f48f4beb2af59de90216a0b03315eccb9a2d61d0ac93d0e',
    'allocator':'9f677d42ef27bab5c02f104b457355c3cb35dfe45d89cc9807e6348146c6a29e'
}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--results', type=Path, default=Path(__file__).parent)
    p.add_argument('--rebuilt', action='store_true')
    args = p.parse_args()
    hashes = None if args.rebuilt else RECORDED
    for phase in ('wire','control','timing','alloc'):
        data = json.loads(gzip.decompress((args.results / f'{phase}.json.gz').read_bytes()))
        hashes = hashes or data['hashes']
        assert hashes == data['hashes']
        rows = data['cells']
        assert [tuple(r[k] for k in ('block','mode','size','n','gap_ms')) for r in rows] == list(schedule(phase))
        groups = defaultdict(dict)
        counts = defaultdict(int)
        for r in rows:
            n = r['n']
            c = r['counts']
            assert c['offered_rpcs'] == n == c['successful_rpcs'] + c['queue_overflows']
            assert all(c[k] == c['successful_rpcs'] for k in
                       ('attempted_rpcs','completed_rpcs','dispatched_rpcs','first_response_samples'))
            assert c['failed_rpcs'] == c['timeouts'] == c['unfinished_rpcs'] == 0
            assert c['queue_overflows'] == c['unstarted_rpcs']
            assert c['status_errors'] == ({'QUEUE_OVERFLOW':c['queue_overflows']} if c['queue_overflows'] else {})
            assert (r['exit'] == 0) == (c['queue_overflows'] == 0)
            for k in ('offered_rpcs','successful_rpcs','queue_overflows'):
                counts[k] += c[k]
            label = (r['block'],r['mode'],r['size'],n)
            groups[r['block'],r['mode']][n]=r
            if phase == 'wire' and r['exit'] == 0:
                w=r['wire']
                assert w['accepted_connections'] == 1 and w['calls'] == r['warm']+n
                assert w['payload_lengths'] == {str(4*(r['size']+11)):w['calls']}
                print(label, 'frames', w['payload_lengths'], 'own DATA+trailer', w['own_trailer_shared'],
                      'writes',w['writes'])
            if 'p99_ns' in r:
                print(label, 'accepted',c['successful_rpcs'], 'rejected',c['queue_overflows'],
                      'completed/s',round(r['qps'],1), 'p99 ms',
                      {key:round(value/1e6,3) for key,value in r['p99_ns'].items()},
                      'cgroup throttled µs',r['throttled_us'])
        if phase in ('timing','alloc'):
            for label, group in sorted(groups.items()):
                n,m=sorted(group)
                a,b=group[n],group[m]
                if a['exit'] or b['exit']:
                    print(label,'incomplete matched N/2N pair')
                    continue
                for role in ('server','client'):
                    if phase=='alloc':
                        cost=[round((end-start)/(m-n),2) for start,end in zip(a[role+'_alloc'],b[role+'_alloc'])]
                        print(label,role,'allocator entries, requested bytes / RPC',cost)
                    else:
                        print(label,role,'CPU µs/RPC',round((b[role+'_ns']-a[role+'_ns'])/(m-n)/1e3,2))
        print(phase, dict(counts))
    print('endpoint and collector SHA-256', hashes)


if __name__=='__main__':
    main()
