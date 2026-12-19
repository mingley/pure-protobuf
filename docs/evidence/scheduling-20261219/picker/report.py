from collections import defaultdict, Counter
from pathlib import Path
from statistics import median
import csv, sys
root=Path(__file__).resolve().parent
mode=sys.argv[1]
groups=defaultdict(dict)
roles=[]
with (root/f"{mode}.csv").open() as src:
    for row in csv.DictReader(src):
        key=int(row['width']),row['shape'],int(row['block'])
        role=row['role']
        if role not in roles:
            roles.append(role)
        assert role not in groups[key]
        groups[key][role] = row
blocks=max(k[2] for k in groups)+1
assert blocks%len(roles)==0
cases=sorted({(key[0],key[1]) for key in groups})
assert len(groups)==len(cases)*blocks
table={}
for k, rows in groups.items():
    assert len(rows)==len(roles)
    assert len({r['order'] for r in rows.values()})==len(roles)
    assert len({(r['checksum'],r['reps']) for r in rows.values()})==1
    table[k]={r: int(row['elapsed_ns'])/int(row['reps']) for r,row in rows.items()}
medians={}
for n,shape in cases:
    for role in roles:
        counts=Counter(groups[n,shape,b][role]['order'] for b in range(blocks))
        assert len(counts)==len(roles) and set(counts.values()) == {blocks//len(roles)}
        ratios=[table[n,shape,b]['before']/table[n,shape,b][role] for b in range(blocks)]
        t=median(table[n,shape,b][role] for b in range(blocks))
        medians[n,shape,role]=t,median(ratios),sum(r>1 for r in ratios)
def cells(n,shape):
    t=medians[n,shape,'before'][0]
    parts=['%3d'%n, '%-12s'%shape, f"{t:7.2f}"]
    for role in roles[1:]:
        cost,ratio,wins=medians[n,shape,role]
        if len(roles)==2:
            parts.extend([f"{cost:7.2f}",f"{ratio:6.3f}",f"{wins:2d}/{blocks}"])
        else:
            parts.append(f"{ratio:9.3f}")
    return " ".join(parts)
print("Width, load shape, median baseline ns, paired speedup by candidate")
print("  N shape         before " + ("candidate ratio wins" if len(roles)==2 else " ".join(f"{r:>9}" for r in roles[1:])))
for n,shape in cases:
    print(cells(n,shape))
with (root/f"{mode}-summary.csv").open("w") as dst:
    summary=csv.writer(dst,lineterminator="\n")
    summary.writerow(['width','shape','role','baseline_ns','ns','paired_speedup','wins','blocks'])
    for n,shape in cases:
        for role in roles[1:]:
            m,r,w=medians[n,shape,role]
            summary.writerow([n,shape,role,medians[n,shape,'before'][0],m,r,w,blocks])
