"""Capture one rotating, CPU-pinned run from replay.sh's work directory."""
import argparse
import csv
import os
from pathlib import Path
import subprocess
import sys

p=argparse.ArgumentParser(description=__doc__)
p.add_argument("work",type=Path)
p.add_argument("--cpu",type=int,required=True)
p.add_argument("--study",choices=["warm","cold","peers","alloc"],required=True)
p.add_argument("--repeat",type=int,choices=[0,1],default=0)
p.add_argument("--cpp-root",type=Path,help="Google C++ 35.1 SDK for the peers study")
a=p.parse_args()
if a.study=="peers" and not a.cpp_root:p.error("--cpp-root is required with --study peers")
root=a.work.resolve()
os.sched_setaffinity(0,{a.cpu})
shapes="wide_id wide_late wide_reverse wide_repeat wide_unknown oneof known sparse shuffled repeated required empty map unknown_first".split()
if a.study=="cold":
    shapes="known shuffled repeated oneof empty wide_repeat wide_unknown wide_late".split()
if a.study=="peers":
    shapes="wide_id wide_late wide_reverse wide_repeat wide_unknown oneof known".split()
writer=csv.writer(sys.stdout,lineterminator="\n")
if a.study=="alloc":
    writer.writerow("shape arm n requests bytes frees digest".split())
    for s in shapes:
        for arm in ("stock","candidate"):
            for n in (256,512):
                vals=subprocess.check_output([root/"out"/f"{arm}-meter",s,str(n)],text=True).strip().split(",")
                writer.writerow([s,arm,*vals])
    raise SystemExit()
writer.writerow("study repeat block position shape link arm_order arm n cpu_ns digest".split())
for b in range(64 if a.study=="cold" else 12):
    for pos in range(len(shapes)):
        i=(pos+b+a.repeat)%len(shapes);s=shapes[i]
        links=["ordinary","seed73"] if a.study=="warm" else ["ordinary"]
        if (b+i+a.repeat)%2:links.reverse()
        for link in links:
            arms=["stock","candidate"]
            if a.study=="peers":
                arms+=["upb"] if s=="known" else ["upb","cpp"]
                shift=(pos+b)%len(arms); arms=arms[shift:]+arms[:shift]
                if (b//len(arms))%2:arms.reverse()
            elif (b+i+int(link=="seed73")+a.repeat)%2:
                arms.reverse()
            for order,arm in enumerate(arms):
                env=None
                if arm=="upb" and s=="known":
                    cmd=[root/"out/google-scalar","cpu","known","64000",root/"probe/wire.bin"]
                elif arm=="upb":
                    cmd=[root/"out/google-wide",root/"wide.mini",root/"wire"/(s+".bin"),s,"64000"]
                elif arm=="cpp":
                    cmd=[root/"out/cpp-wide",root/"wire"/(s+".bin"),s,"64000"]
                    env=dict(os.environ,LD_LIBRARY_PATH=str(a.cpp_root.resolve()/"lib"))
                elif a.study=="cold":
                    cmd=[root/"out"/f"{arm}-{link}","cold",s]
                else:
                    cmd=[root/"out"/f"{arm}-{link}",s,"64000"]
                row=subprocess.check_output(cmd,text=True,env=env).strip().split(",")
                writer.writerow([a.study,a.repeat,b,pos,s,link,order,arm,*row])
