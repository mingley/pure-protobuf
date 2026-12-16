"""Check the paired instruction and allocation probes."""
import json, sys
from pathlib import Path

CASES = ('first9', 'first16', 'first8', 'first17', 'first256', 'append16',
         'parse16', 'cached16', 'constset16', 'read16', 'segments8',
         'first1', 'first15', 'first32', 'set16', 'parse256')


def capture(arm):
    from common import measure
    data = {}
    for case in CASES:
        a = measure.sample(arm, 'pbrs', case, 'alloc', 0)
        assert a == measure.sample(arm, 'pbrs', case, 'alloc', 1)
        i = [measure.sample(arm, 'pbrs', case, 'ir', q)[-1] for q in (0,1)]
        data[case] = dict(calls=int(a[3])/a[0], size=int(a[4])/a[0],
                          instructions=(i[1]-i[0])/500, raw=i)
    Path(arm + '.json').write_text(json.dumps(data, indent=1) + '\n')


if not __debug__:
    raise SystemExit("Run without -O")
arms = ("base", "new")
if "--capture" in sys.argv:
    for arm in arms:
        capture(arm)
a, b = [json.loads(Path(v+'.json').read_text()) for v in arms]
assert tuple(a) == tuple(b) == CASES
for name in CASES:
    for row in (a[name], b[name]):
        i, j = row['raw']
        assert row['instructions'] == (j-i)/500 > 0
    keys = ('calls', 'size', 'instructions')
    print(name, *[f'{a[name][k]:g}/{b[name][k]:g}' for k in keys])
