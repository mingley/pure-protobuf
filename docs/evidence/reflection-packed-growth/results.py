"""Replay the paired clocks and check vector growth and segmented input costs."""
import csv
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "reflection-packed-insert"))
from compare import CASES, capture, read, show


def segments(folder):
    keys = sorted(str(p.with_suffix("")) for p in Path("segments").glob("*.bin"))
    assert len(keys) == 20
    rows = subprocess.check_output([
        "valgrind", "--tool=callgrind", "--quiet", "--compress-pos=no", "--compress-strings=no",
        "--separate-callers=8", "--dump-before=reflection_screen::batch",
        "--dump-after=reflection_screen::batch", "--callgrind-out-file=segments.cg",
        "./clocked", "cost", "pbrs", *keys], text=True).splitlines()
    costs = {}
    for i, (key, row) in enumerate(zip(keys, rows, strict=True), 1):
        assert row.split()[0] == key
        lines = Path(f"segments.cg.{2*i}").read_text().splitlines()
        assert "desc: Trigger: --dump-after=reflection_screen::batch" in lines
        count, = (int(x.split()[1]) for x in lines if x.startswith("summary: "))
        costs[Path(key).name] = count
    (folder / "segments.json").write_text(json.dumps(costs, indent=2) + "\n")


def report(folder):
    show(folder)
    old, new = folder / "before", folder / "after"
    a, b = (read(p / "data.json.gz")["cost"]["pbrs"] for p in (old, new))
    pairs = read(folder / "paired.json.gz")["pairs"]
    ratios = {k: [p["peer"][k][2] / p["new"][k][2] for p in pairs] for k in CASES}
    print("Less CPU in every block", [k for k, r in ratios.items() if min(r) > 1])
    print("More CPU in every block", [k for k, r in ratios.items() if max(r) < 1])
    print("At least 3x in every block", [k for k, r in ratios.items() if min(r) >= 3])

    for key in CASES:
        def ir(row):
            return sum(row[key]["ir_256"].values())
        assert ir(b) <= 1.01 * ir(a)
        assert b[key]["requests"] <= a[key]["requests"]
        assert b[key]["requested"] <= a[key]["requested"]
        if key in ("words", "double"):
            assert ir(b) <= 0.98 * ir(a)
            drops = [sum(n for k, n in row[key]["ir_256"].items() if k.startswith(
                "core::ptr::drop_glue::<pbrs::dynamic::")) / 256 for row in (a, b)]
            improvement = [p["old"][key][2] / p["new"][key][2] for p in pairs]
            print(key, "dynamic drop glue self instructions", drops, "CPU old/new",
                  *(round(fn(improvement), 3) for fn in (min, median, max)))

    def memory(path):
        with (path / "growth.csv").open() as f:
            return {k: tuple(map(int, v)) for k, *v in list(csv.reader(f))[1:]}
    before, after = map(memory, (old, new))
    assert len(before) == 72 and before.keys() == after.keys()
    for key, row in before.items():
        assert row[2:] == after[key][2:], key  # retained bytes and all peer results
        assert row[0] >= after[key][0] and row[1] >= after[key][1], key
    print("Fewer requests, same held bytes", sum(r[0] > after[k][0] for k, r in before.items()),
          "of", len(before))
    x, y = (json.loads((p / "segments.json").read_text()) for p in (old, new))
    assert len(x) == 20 and x.keys() == y.keys() and x.keys() <= before.keys()
    for k in x:
        print(f"{k:24} instructions {x[k]/256:.1f} -> {y[k]/256:.1f} ({100*(y[k]/x[k]-1):+.2f}%)")


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture()
        report(Path.cwd())
    elif sys.argv[1:2] == ["--segments"]:
        segments(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]) if len(sys.argv) == 2 else HERE)
