import csv,os,subprocess,sys
from pathlib import Path
from statistics import median

root=Path(sys.argv[1]).resolve()
os.chdir(root)
os.sched_setaffinity(0,{int(sys.argv[2])})
rev=int(sys.argv[3]);out=root/f"capture-{rev}";out.mkdir()
stats=Path("/sys/fs/cgroup/cpu.stat")
shapes="known empty required sparse oneof map mixed live4 varint forward".split()
def call(shape,arm,mode,n):
    if arm=="upb":
        cshape=("known" if shape=="known" else "forward")
        wire=("probe/wire.bin" if cshape=="known" else "forward.bin")
        cmd=["out/upb",mode,cshape,str(n),wire]
    else:
        cmd=[f"out/{arm}-{mode}",shape,str(n)]
    return subprocess.check_output(cmd,text=True).strip().split(",")
(out/"cgroup-before.txt").write_text(stats.read_text())
with (out/"alloc.csv").open("w",newline="") as f:
    w=csv.writer(f,lineterminator="\n");w.writerow("shape arm n requests bytes frees digest".split())
    for s in shapes:
        for a in (["stock","candidate","upb"] if s in ["known","forward"] else ["stock","candidate"]):
            for n in [256,512]:
                w.writerow([s,a,*call(s,a,"meter",n)])
rows=[]
for block in range(12):
    for pos in range(len(shapes)):
        i=(block+pos+rev)%len(shapes);s=shapes[i]
        arms=["stock","candidate"]
        if (block+i+rev)%2:arms.reverse()
        if s in ["known","forward"]:arms.insert((block+rev)%3,"upb")
        for rank,a in enumerate(arms):
            rows.append([block,pos,s,rank,a,*call(s,a,"cpu",96000)])
(out/"cgroup-after.txt").write_text(stats.read_text())
with (out/"cpu.csv").open("w",newline="") as f:
    w=csv.writer(f,lineterminator="\n");w.writerow("block position shape order arm n cpu_ns digest".split());w.writerows(rows)
