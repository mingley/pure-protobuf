"""Measure rebuilt binaries; emit raw process CPU samples to stdout."""
import argparse
import csv
import os
from pathlib import Path
import subprocess
import sys

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("work", type=Path)
p.add_argument("--cpu", type=int, required=True)
p.add_argument("--capture", choices=("first","second","layout","defaults"), required=True)
a = p.parse_args()
work = a.work.resolve()
os.sched_setaffinity(0, {a.cpu})
shapes = "known varint bytes fixed group forward two eight many empty required oneof map".split()
peer_shapes = frozenset(shapes[:9])
if a.capture == "layout":
    shapes = "oneof varint known many".split()
elif a.capture == "defaults":
    shapes = "oneof varint known many two empty required map group forward".split()
w = csv.writer(sys.stdout, lineterminator="\n")
w.writerow("capture block position shape link arm_order arm n cpu_ns digest".split())
for block in range(12):
    for pos in range(len(shapes)):
        repeat = int(a.capture == "second")
        i = (pos + block + repeat) % len(shapes)
        shape = shapes[i]
        links = ["cpu", "23", "71"] if a.capture == "layout" else ["cpu"]
        for j in range(len(links)):
            link = links[(block + j) % len(links)]
            arms = ["stock", "candidate"]
            if a.capture in ("first","second"):
                if shape in peer_shapes:
                    arms.append("upb")
                shift = (block + i + repeat) % len(arms)
                arms = arms[shift:] + arms[:shift]
                if (block // len(arms) + repeat) % 2:
                    arms.reverse()
            elif a.capture == "layout":
                if (block + pos + j) % 2:
                    arms.reverse()
            elif (block + i) % 2:
                arms.reverse()
            n = 48000 if a.capture in ("first","second") else 96000
            for rank, arm in enumerate(arms):
                if arm == "upb":
                    cmd = [work/"out/direct-upb","cpu",shape,str(n),work/"wire"/f"{shape}.bin"]
                else:
                    cmd = [work/"out"/f"{arm}-{link}",shape,str(n)]
                values = subprocess.check_output(cmd,text=True).strip().split(",")
                w.writerow([a.capture,block,pos,shape,link,rank,arm,*values])
