"""Verify every decoded record independently from fixed fixture bytes and budget."""
import collections
import gzip
import sys
from decode import decode
import json
from pathlib import Path

BASE = [('a', b'1'), ('b-long', b'12345'), ('c', b'3'), ('d-bin', bytes([0, 255, 128]))]
TYPES = {'CLIENT_HEADER': 1, 'SERVER_HEADER': 2, 'SERVER_TRAILER': 3}
MASK = b'[REDACTED]'


def complete(profile, mode, event):
    fields = BASE.copy()
    if profile == 'java':
        trace = [('grpc-trace-bin', bytes([0,TYPES[event]]))]
        if event == 'CLIENT_HEADER':
            return fields + trace
        if event == 'SERVER_HEADER':
            return [('content-type',b'application/grpc'),
                    ('grpc-accept-encoding',b'identity, deflate, gzip')] + trace + fields
        return trace + fields
    if mode in ('mask','auth','maskedbinary'):
        fields[-1] = ('d-bin', MASK)
        if event == 'CLIENT_HEADER':
            if mode == 'auth': fields = []
            elif mode == 'mask': fields = [('x-mask',MASK),('z',b'1')]
    received = (mode == 'server') == (event == 'CLIENT_HEADER')
    if received: fields.append(('grpc-trace-bin',bytes([0,TYPES[event]])))
    return fields


def truncate(profile, cap, fields):
    out = []
    cut = False
    left = 2**64 if cap == 'full' else cap
    for key, value in fields:
        if key != 'grpc-trace-bin':
            if profile == 'native-before':
                cut |= len(value)>left
                value = value[:left]
            else:
                size = len(key.encode('ascii')) + len(value)
                if size > left:
                    cut = True
                    continue
                left -= size
        out.append([key,value.hex()])
    return (out,cut)


if __name__=='__main__':
    archive = None
    if len(sys.argv) > 1:
        with gzip.open(sys.argv[1], "rt") as f:
            archive = json.load(f)
    for profile, count in [('java',21),('native-before',66),('native-after',66)]:
        if archive is None:
            rows = [json.loads(line) for line in Path(profile+'.jsonl').read_text().splitlines()]
        else:
            rows = []
            for raw in archive[profile]:
                row = decode(raw["cap"], raw["entry"])
                if "mode" in raw:
                    row["mode"] = raw["mode"]
                rows.append(row)
        assert len(rows)==count
        groups=collections.defaultdict(list)
        for row in rows:
            mode=row.get('mode','client')
            assert row['logger']==('SERVER' if mode=='server' else 'CLIENT')
            full=complete(profile,mode,row['type'])
            want=truncate(profile,row['cap'],full)
            assert (row['metadata'],row['truncated'])==want,(profile,row,want)
            groups[mode,row['cap']].append(row['type'])
        assert all(events==list(TYPES) for events in groups.values())
        print(f'{profile}: {len(groups)} RPCs, {len(rows)} records verified')
