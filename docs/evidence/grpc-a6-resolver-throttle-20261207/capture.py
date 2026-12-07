#!/usr/bin/env python3
"""Counterbalanced same-host screen. One process per implementation and cell."""
import argparse, csv, itertools, json, os, pathlib, platform, subprocess, time

base = pathlib.Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument("--candidate", required=True)
p.add_argument("--build-root", type=pathlib.Path, default=base / "build")
p.add_argument("--baseline", default="baseline")
p.add_argument("--also", action="append", default=[])
p.add_argument("--cpus", required=True)
p.add_argument("--rounds", type=int, default=8)
p.add_argument("--states", default="fixed,updated,stale")
p.add_argument("--output", type=pathlib.Path, required=True)
args = p.parse_args()
n = len(args.cpus.split(","))
assert n in (1,4)
args.output.mkdir(parents=True, exist_ok=False)
def systemfile(path):
    try: return pathlib.Path(path).read_text().strip()
    except OSError: return None
def stats():
    return {k:int(v) for k,v in (line.split() for line in systemfile('/sys/fs/cgroup/cpu.stat').splitlines())}
labels_all = [args.baseline, *args.also, args.candidate]
assert len(set(labels_all)) == len(labels_all)
permutations = list(itertools.permutations(labels_all))
meta = {"cpu_list":args.cpus,"machine":platform.uname()._asdict(),"start_epoch":time.time(),"rounds":args.rounds,
        "cgroup_max":systemfile('/sys/fs/cgroup/cpu.max'),"cpu_pressure":systemfile('/proc/pressure/cpu'),
        "cpuset":systemfile('/sys/fs/cgroup/cpuset.cpus.effective'),"before":stats(),
        "binaries":{label:json.loads((args.build_root/label/'build.json').read_text())['binary_sha256']
                    for label in labels_all}}
(args.output/'capture.json').write_text(json.dumps(meta,indent=2)+'\n')
states = args.states.split(",")
assert len(set(states))==len(states) and set(states) <= {"fixed","updated","stale"}
cells = list(itertools.product(["public","terminal"],states))
with (args.output/"raw.csv").open("x") as stream:
    out=csv.writer(stream, lineterminator="\n")
    out.writerow(["block","order","position","mode","state","workers","implementation","per_worker","warm_per_worker","sample_every",
        "cycles","wall_ns","cpu_ns","samples","p50_ns","p95_ns","p99_ns","selected_full","throttle_periods","throttled_us"])
    for block in range(args.rounds):
        order=cells[block%len(cells):]+cells[:block%len(cells)]
        if block%2: order.reverse()
        for pos,(mode,state) in enumerate(order):
            labels=permutations[(block + cells.index((mode,state))) % len(permutations)]
            it = (98304 if mode=="public" else 262144) if n==1 else (2048 if mode=="public" else 65536)
            warm=min(4096,it//4)
            rate=32 if mode=="public" and n==4 else 128
            for rank,label in enumerate(labels):
                before=stats()
                cmd=[args.build_root/label/"probe","measure",mode,state,args.cpus,str(it),str(warm),str(rate)]
                r=subprocess.check_output(cmd,text=True,timeout=15).strip().split(",")
                assert len(r)==8 and int(r[0])==it*n and int(r[3])==(it*n)//rate
                after=stats()
                out.writerow([block,pos,rank,mode,state,n,label,it,warm,rate,*r,after["nr_throttled"]-before["nr_throttled"],after["throttled_usec"]-before["throttled_usec"]])
                stream.flush()
meta.update({"after":stats(),"end_epoch":time.time()})
(args.output/'capture.json').write_text(json.dumps(meta,indent=2)+'\n')
print(f'{len(cells)*len(labels_all)*args.rounds} rows in {args.output}')
