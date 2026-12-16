"""Check native bidi dispatch for at least 2% fewer Ir and no regressed controls."""
import json
import statistics
from pathlib import Path

def records(filename):
    return list(map(json.loads, Path(filename).read_text().splitlines()))


def by_role(filename, name):
    return {r['role']: r for r in records(filename) if r['method'] == name}


for method in ('bidi_streaming', 'client_streaming', 'server_streaming', 'unary'):
    rows = by_role('moves.jsonl', method)
    old, new = rows['base'], rows['owned']
    print(method, old['prologue_bytes'], '->', new['prologue_bytes'])
    assert old['direct_memcpy_bytes'].count(664) == 1
    assert 664 not in new['direct_memcpy_bytes']
    assert new['prologue_bytes'] <= old['prologue_bytes'] * 1.02

assert records('base-layout.jsonl') == records('owned-layout.jsonl')
assert len(records('check.jsonl')) == 16
for method in ('bidi', 'upload', 'download', 'unary'):
    medians = {}
    for role in ('base', 'owned'):
        pairs = []
        for rep in range(3):
            pair = {r['calls']: r['ir'] for r in records('cg.jsonl')
                    if (r['op'], r['role'], r['repetition']) == (method, role, rep)}
            pairs.append((pair[136] - pair[40]) / 96)
        medians[role] = statistics.median(pairs)
    change = medians['owned'] / medians['base'] - 1
    print(method, medians, f'{change:+.3%}')
    assert change <= (-.02 if method == 'bidi' else .02)

for method in ('bidi', 'upload', 'download', 'unary'):
    for width in (54, 1024):
        for metric in ('alloc', 'alloc_bytes', 'future'):
            medians = {}
            for role in ('base', 'owned'):
                pairs = []
                for rep in range(3):
                    pair = {r['calls']: r[metric] for r in records('owned-count.jsonl')
                            if (r['op'], r['width'], r['role'], r['repetition'])
                            == (method, width, role, rep)}
                    if metric == 'future':
                        assert pair[136] == pair[40]
                        pairs.append(pair[136])
                    else:
                        pairs.append((pair[136] - pair[40]) / 96)
                medians[role] = statistics.median(pairs)
            print(method, width, metric, medians)
            limit = 1 if metric == 'future' else 1.02
            assert medians['owned'] <= limit * medians['base']
