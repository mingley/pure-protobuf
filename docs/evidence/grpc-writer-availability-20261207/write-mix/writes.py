#!/usr/bin/env python3
"""Recover the ordered response-frame composition of every accepted socket write."""
import argparse
import hashlib
from pathlib import Path
import sys
from packet_io import put, get

class RecordingDecoder:
    def __init__(self, decoder):
        self.decoder = decoder
        self.rows = None

    def verified_stream(self, server, client, count):
        wire, peer, calls, frames = self.decoder.verified_stream(server, client, count)
        rows = []
        first = 0
        for start, end, syscall in calls:
            while frames[first][1] <= start:
                first += 1
            sizes = [0, 0, 0, 0]
            for lo, hi, label in frames[first:]:
                if lo >= end:
                    break
                slot = {'initial_HEADERS': 0, 'DATA': 1, 'trailing_HEADERS': 2}.get(label, 3)
                sizes[slot] += min(end, hi) - max(start, lo)
            assert sum(sizes) == end - start
            unconfirmed = max(0, end - max(start, len(peer)))
            rows.append([syscall, *sizes, unconfirmed])
        assert sum(sum(r[1:5]) for r in rows) == len(wire)
        assert sum(r[5] for r in rows) == len(wire) - len(peer)
        self.rows = rows
        return wire, peer, calls, frames

def schedule():
    shapes = [(4,1), (16,1), (16,8), (4,8)]
    for block in (0,1):
        for shape in shapes if block == 0 else reversed(shapes):
            order = ['base','candidate'] if (block + shapes.index(shape)) % 2 == 0 else ['candidate','base']
            order.insert((block + shapes.index(shape)) % 3, 'tonic')
            for name in order:
                yield block+1,name,*shape,(32,64)[block],0

def summarize(rows):
    result = {label:[0,0] for label in ('initial','data','trailer','mixed/control')}
    for _, h, d, t, c, _ in rows:
        if d:
            label = 'data'
        elif h and not(t or c):
            label = 'initial'
        elif t and not(h or c):
            label = 'trailer'
        else:
            label = 'mixed/control'
        result[label][0] += 1
        result[label][1] += h+d+t+c
    return result

def verify(doc):
    assert [tuple(c['spec']) for c in doc['cells']] == list(schedule())
    for c in doc['cells']:
        *_, n, _ = c['spec']
        assert c['client']['successful_rpcs'] == c['client']['first_response_samples'] == n
        assert c['wire']['peer_bytes'] == sum(sum(r[1:5])-r[5] for r in c['writes'])
        assert len(c['writes']) == c['wire']['writes']
        print(c['spec'],summarize(c['writes']))

def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for name in ('repo','base','candidate','output'):
        ap.add_argument('--'+name,type=Path)
    ap.add_argument('--check',action='store_true')
    args = ap.parse_args()
    path = args.output or Path(__file__).with_name('ordered-writes.json.gz')
    if args.check:
        return verify(get(path))
    scripts = args.repo/'docs/evidence'
    sys.path[:0] = [str(scripts/'grpc-writer-availability-20261207/terminal-grant'),str(scripts/'grpc-stream-shapes-20261203')]
    import screen, fd_writes, h2_frames
    base = args.base.resolve()
    candidate = args.candidate.resolve()
    doc = {'source':'84a79e840bca6f58665ed1d275e9dd1063036c75',
           'base_sha256': hashlib.sha256(base.read_bytes()).hexdigest(),
           'candidate_sha256':hashlib.sha256(candidate.read_bytes()).hexdigest(),'cells':[]}
    for spec in schedule():
        decoder = RecordingDecoder(h2_frames)
        row = screen.capture(base,candidate if spec[1]=='candidate' else base,spec,'wire',(fd_writes,decoder))
        row['writes'] = decoder.rows
        doc['cells'].append(row)
        put(path, doc)
    verify(doc)

if __name__ == '__main__':
    main()
