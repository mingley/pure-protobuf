"""Paired fresh-process comparisons on a single CPU. Run after build.sh."""
from pathlib import Path
from statistics import median
from subprocess import check_output
import csv
import os
import argparse

cases = {"node1": 1000000, "node4": 250000, "node8": 150000, "envelope": 350000,
         "parse4": 125000, "read4": 80000, "duplicate": 100000, "forward4": 100000}
variants, peers = ("base", "new"), ("pbrs", "prost")

def stat():
    cpu = Path("/sys/fs/cgroup/cpu.stat")
    return dict((s[0], int(s[1])) for s in map(str.split, cpu.read_text().splitlines())) if cpu.exists() else {}

def run():
    core = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {core})
    before = stat()
    with open("samples.csv", "x", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("block","mode","case","variant","peer","iters","cpu_ns","wall_ns","calls","bytes"))
        for mode,n in (("cpu",8),("alloc",2)):
            for block in range(n):
                seq = list(cases)[block:] + list(cases)[:block]
                for j,case in enumerate(seq):
                    iters = cases[case] if mode == "cpu" else 2000
                    for i,peer in enumerate(peers[::1 if (j + block // 2) % 2 else -1]):
                        for v in variants[::1 if (i + block) % 2 else -1]:
                            binary = "./" + v + (".alloc" if mode == "alloc" else "")
                            out = check_output([binary,case,peer,str(iters)],text=True).strip().split(",")
                            assert len(out) == 4 and bool(out[2]) == (mode == "alloc"), out
                            w.writerow((block,mode,case,v,peer,iters,*out))
    delta = {k:x - before[k] for k,x in stat().items()}
    Path("stats.txt").write_text(f"pinned_cpu={core}\ncgroup_delta={delta}\n")

def summarize(path):
    with path.open(newline="") as source:
        data = list(csv.DictReader(source))
    assert len(data) == 320
    print("case       peer      ns_base   ns_new  med_ratio min_ratio max_ratio wins  calls(B->N) bytes(B->N)")
    for case in cases:
        for peer in peers:
            def values(mode,col,variant):
                rows = sorted((r for r in data if (r["mode"],r["case"],r["peer"],r["variant"]) == (mode,case,peer,variant)), key=lambda r:int(r["block"]))
                assert [int(r["block"]) for r in rows] == list(range(8 if mode=="cpu" else 2))
                return [int(r[col]) / int(r["iters"]) for r in rows]
            b,n = (values("cpu","cpu_ns",v) for v in variants)
            ratios = [x/y for x,y in zip(b,n)]
            def alloc(col):
                out = []
                for v in variants:
                    a,b = values("alloc",col,v)
                    assert a==b
                    out.append(f"{a:g}")
                return "->".join(out)
            print(f"{case:<10} {peer:<6} {median(b):9.2f} {median(n):8.2f} {median(ratios):9.3f} {min(ratios):9.3f} {max(ratios):9.3f} {sum(x>1 for x in ratios):3}/8  {alloc('calls'):>10} {alloc('bytes'):>10}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--summarize", type=Path, metavar="CSV", help="replay saved samples")
    action.add_argument("--run", action="store_true", help="measure scratch binaries")
    args = parser.parse_args()
    if args.run:
        run()
    summarize(args.summarize or Path("samples.csv"))
