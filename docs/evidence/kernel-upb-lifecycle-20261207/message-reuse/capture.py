"""Capture matched fresh and 16-use public parse lifecycles on one Linux core."""
import argparse
import csv
import os
from pathlib import Path
import subprocess

SHAPES = ("empty", "scalars", "wide", "oneof", "child", "map")
N = 80_000

def invoke(work, mode, impl, shape, n, group):
    args = ([work/"c", mode, str(n), str(group), work/"probe/wire.bin"] if impl == "upb"
            else [work/mode, shape, str(n), str(group)])
    return subprocess.check_output(args, text=True).strip().split(",")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--cpu", type=int, required=True)
    p.add_argument("--reverse", action="store_true")
    a = p.parse_args()
    work = a.work.resolve()
    os.sched_setaffinity(0, {a.cpu})
    a.output.mkdir()
    for name in ("cpu", "meter"):
        subprocess.run([work/name, "verify"], check=True)
    with (a.output/"allocations.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("shape","impl","group","requests","requested_bytes","free_calls","live_before_drop","live_after_drop","digest"))
        for shape in SHAPES:
            for impl in (("pbrs","upb") if shape == "scalars" else ("pbrs",)):
                for group in (1,16,256):
                    values = invoke(work, "meter", impl, shape, group, group)
                    if impl == "upb":
                        values = [*values[:3], "", "", values[3]]
                    w.writerow([shape, impl, group, *values])
    stats = Path("/sys/fs/cgroup/cpu.stat")
    (a.output/"before.txt").write_text(stats.read_text())
    with (a.output/"samples.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("block","position","shape","order","impl","group","n","cpu_ns","digest"))
        for block in range(12):
            for position in range(len(SHAPES)):
                index = (position + block + int(a.reverse)) % len(SHAPES)
                shape = SHAPES[index]
                if shape == "scalars":
                    arms = [("pbrs",1), ("upb",1), ("upb",16), ("pbrs",16)]
                    shift = (block + int(a.reverse)) % len(arms)
                    arms = arms[shift:] + arms[:shift]
                    if (block//4 + int(a.reverse))%2:
                        arms.reverse()
                else:
                    arms = [("pbrs",1), ("pbrs",16)]
                    if (index + block + int(a.reverse)) % 2:
                        arms.reverse()
                for order, (impl, group) in enumerate(arms):
                    cpu, digest = invoke(work, "cpu", impl, shape, N, group)
                    w.writerow((block,position,shape,order,impl,group,N,cpu,digest))
    (a.output/"after.txt").write_text(stats.read_text())

if __name__ == "__main__":
    main()
