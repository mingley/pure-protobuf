"""Run all six orders of two identical base launches and one new launch, four times."""
from itertools import permutations
import csv
from pathlib import Path
import sys
from statistics import median
from capture import cases, run


def stat():
    cpu = Path("/sys/fs/cgroup/cpu.stat")
    return dict((s[0], int(s[1])) for s in map(str.split, cpu.read_text().splitlines())) if cpu.exists() else {}

def collect(folder):
    before = stat()
    with (folder/"triplets.csv").open("x",newline="") as f:
        w=csv.writer(f,lineterminator="\n")
        w.writerow(["round","case","arm","count","cpu_ns","wall_ns"])
        for block,arms in enumerate(list(permutations(("base","same","new")))*4):
            offset=block%len(cases)
            for case in list(cases)[offset:]+list(cases)[:offset]:
                n=cases[case]*4
                for arm in arms:
                    cpu,wall=run("base" if arm=="same" else arm,case,"pbrs",n)
                    w.writerow([block,case,arm,n,cpu,wall])
            f.flush()
    delta={k:v-before[k] for k,v in stat().items()}
    (folder/"triplet-stats.txt").write_text(str(delta)+"\n")

def report(folder):
    rows=list(csv.DictReader((folder/"triplets.csv").open()))
    assert len(rows)==24*3*len(cases)
    print("case         CPU (new, same)        wall (new, same)       faster CPU (new, same)")
    for case,count in cases.items():
        data=[r for r in rows if r["case"]==case]
        assert len(data)==72 and all(int(r["count"])==count*4 for r in data)
        for i,order in enumerate(list(permutations(("base","same","new")))*4):
            assert tuple(r["arm"] for r in data if int(r["round"])==i)==order
        pairs={}
        for col in ("cpu_ns","wall_ns"):
            base,new,same=([float(r[col]) for r in data if r["arm"]==a] for a in ("base","new","same"))
            for arm,x in (("new",new),("same",same)):
                pairs[col,arm]=[a/b-1 for a,b in zip(x,base)]
        changes = "    ".join(f'{median(q):+6.2%}' for q in pairs.values())
        wins = " / ".join(f'{sum(x<0 for x in q):2}/24' for q in list(pairs.values())[:2])
        print(f"{case:10} {changes}          {wins}")

if __name__=="__main__":
    if not __debug__:
        raise SystemExit("Do not run with -O")
    folder=Path(__file__).resolve().parent
    if sys.argv[1:]==["--run"]:
        collect(folder)
    report(folder)
