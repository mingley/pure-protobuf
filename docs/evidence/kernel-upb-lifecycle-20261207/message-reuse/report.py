"""Compute paired process CPU ratios and verify all allocator observations."""
import csv
from pathlib import Path
from statistics import median
import sys

def rows(file):
    with file.open() as input_file:
        return list(csv.DictReader(input_file))

def report(folder):
    from capture import SHAPES
    samples = rows(folder/"samples.csv")
    counts = rows(folder/"allocations.csv")
    assert len(samples) == 168 and len(counts) == 21
    print("capture shape impl median_fresh_ns median_group16_ns fresh/group16 halves positives range")
    for shape in SHAPES:
        for impl in (("pbrs","upb") if shape=="scalars" else ("pbrs",)):
            groups = {}
            for k in (1,16):
                values = [r for r in samples if r["shape"]==shape and r["impl"]==impl and r["group"]==str(k)]
                assert [int(r["block"]) for r in values] == list(range(12))
                assert all(r["n"] == "80000" for r in values)
                groups[k] = [int(r["cpu_ns"])/int(r["n"]) for r in values]
                assert len({r["digest"] for r in samples if r["shape"] == shape}) == 1
            f, reuse = groups[1], groups[16]
            ratios = [x/y for x,y in zip(f,reuse)]
            print(folder.name,shape,impl,f"{median(f):.2f} {median(reuse):.2f} {median(ratios):.3f}",
                  f"{median(ratios[:6]):.3f}/{median(ratios[6:]):.3f} {sum(r>1 for r in ratios)}/12",
                  f"{min(ratios):.3f}..{max(ratios):.3f}")
    for k in (1,16):
        ru = [r for r in samples if r["shape"]=="scalars" and r["group"]==str(k) and r["impl"]=="pbrs"]
        up = [r for r in samples if r["shape"]=="scalars" and r["group"]==str(k) and r["impl"]=="upb"]
        print(folder.name,"six-scalar C upb/pbrs group",k,f"{median(int(c['cpu_ns'])/int(s['cpu_ns']) for s,c in zip(ru,up)):.3f}")
    assert all(r["live_after_drop"]=="0" for r in counts if r["impl"]=="pbrs")
    assert all({int(r["group"]) for r in counts if r["shape"]==s}=={1,16,256} for s in SHAPES)
    cpu_stats = [dict(line.split() for line in (folder/f"{s}.txt").read_text().splitlines()) for s in ("before","after")]
    print(folder.name, "throttle events / us", *(int(cpu_stats[1][k])-int(cpu_stats[0][k]) for k in ("nr_throttled","throttled_usec")))

if __name__ == "__main__":
    folders = [Path(a) for a in sys.argv[1:]]
    for folder in folders:
        report(folder)
    if len(folders)>1:
        assert all((folder/"allocations.csv").read_bytes()==(folders[0]/"allocations.csv").read_bytes() for folder in folders[1:])
