import sys
from pathlib import Path
import json
from recheck import MIX

if '--capture' in sys.argv:
    import probe
    out = {}
    for case, (op, count, _) in MIX.items():
        data = {}
        for arm in ('base','new','prost'):
            x = probe.run(arm,op,count,'alloc',1024)
            assert x == probe.run(arm,op,count,'alloc',1024)
            i = [probe.run(arm,op,count,'ir',k) for k in (1024,2048)]
            data[arm] = dict(counts=x, raw=i)
            for k in (1024,2048):
                Path(f'{arm}.{op}.{count}.{k}.out').unlink()
        print(case,data,flush=True)
        out[case]=data
    Path('mixed.json').write_text(json.dumps(out,indent=1)+'\n')
rows=json.loads(Path('mixed.json').read_text())
for name in MIX:
    costs=[]
    for arm in ('base','new','prost'):
        a,b = rows[name][arm]['counts']
        x,y = rows[name][arm]['raw']
        costs.append((a/1024,b/1024,(y-x)/1024))
    print(name,*costs,f'{100*(costs[1][2]/costs[0][2]-1):+.2f}%')
