"""Verify samples and summarize paired process CPU for both public parse modes."""
import csv
from pathlib import Path
from statistics import median
import sys

def read(path):
    with path.open() as f:
        return list(csv.DictReader(f))

def main(path):
    rows = read(path/"cpu.csv")
    counts = read(path/"counts.csv")
    assert len(rows) == 72 and len(counts) == 12
    print("capture shape strict_ns partial_ns strict/partial halves wins range requests,bytes,frees/op")
    for shape in ("scalars", "required", "nested"):
        st, pt, ratios = [], [], []
        for block in range(12):
            pair = [r for r in rows if r["shape"] == shape and int(r["block"]) == block]
            assert len(pair) == 2
            (s, p) = sorted(pair, key=lambda r: r["mode"] != "strict")
            assert (s["mode"], p["mode"]) == ("strict", "partial")
            assert s["digest"] == p["digest"] and s["n"] == p["n"] == "200000"
            st.append(int(s["cpu_ns"]) / int(s["n"]))
            pt.append(int(p["cpu_ns"]) / int(p["n"]))
            ratios.append(st[-1]/pt[-1])
        alloc = [r for r in counts if r["shape"] == shape]
        assert {(r["mode"], r["n"]) for r in alloc} == {(mode, n) for mode in ("strict", "partial") for n in ("256", "512")}
        unit = {tuple(int(r[k]) // int(r["n"]) for k in ("requests", "bytes", "frees")) for r in alloc}
        assert len(unit) == 1
        assert all(int(r[k]) % int(r["n"]) == 0 for r in alloc for k in ("requests", "bytes", "frees"))
        print(path.name, shape, f"{median(st):.2f} {median(pt):.2f} {median(ratios):.3f} "
              f"{median(ratios[:6]):.3f}/{median(ratios[6:]):.3f} {sum(r>1 for r in ratios)}/12 "
              f"{min(ratios):.3f}..{max(ratios):.3f}", next(iter(unit)))
    before, after = [dict(line.split() for line in (path/f"cgroup-{s}.txt").read_text().splitlines()) for s in ("before","after")]
    print(path.name, "cgroup throttle events/us", int(after["nr_throttled"])-int(before["nr_throttled"]),
          int(after["throttled_usec"])-int(before["throttled_usec"]))

for arg in sys.argv[1:]:
    main(Path(arg))
