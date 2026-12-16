"""Validate both builds and print all matched rows from the repository root."""
from contextlib import redirect_stdout
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
EVIDENCE = Path("docs/evidence")
DRIVER = run_path(str(EVIDENCE / "kernel-packed-decode/timing.py"))
SIZES = {
    "numeric": DRIVER["SIZES"],
    "bytes": run_path(str(EVIDENCE / "kernel-byte-headers/bytes_timing.py"))["timing"].SIZES,
    "extras": run_path(str(HERE / "controls.py"))["SIZES"],
}


def block(path, sizes):
    stats = []
    for file in ("pre", "post"):
        values = dict(line.split() for line in (path / file).read_text().splitlines())
        stats.append((int(values["nr_throttled"]), int(values["throttled_usec"])))
    if stats[0] != stats[1]:
        raise ValueError(f"CPU throttling in {path}")
    data = DRIVER["read"](path, sizes)
    for row in data:
        if type(row["n"]) is not int or any(
            type(x) is not int for a in DRIVER["ARMS"] for x in row[a]
        ):
            raise ValueError(f"invalid counters in {path}")
    return data


def captures(root=HERE):
    for mode in ("parse", "clone"):
        for suite, sizes in SIZES.items():
            a, b = (block(root / phase / mode / suite, sizes) for phase in ("first", "repeat"))
            if a == b:
                raise ValueError(f"duplicate {mode}/{suite} capture")
            yield mode, suite, sizes, a + b


def ratio(rows, earlier, metric=0):
    return median(row[earlier][metric] / row["fast"][metric] for row in rows)


def selection(suite, sizes, rows):
    keep = {"bytes": {"empty", "single"}, "numeric": {"empty", "scalar", "blob"},
            "extras": {"unique1024"}}[suite]
    half = len(rows) // 2
    for part in (rows[:half], rows[half:]):
        for name in sizes:
            group = [r for r in part if r["case"] == name]
            if ratio(group, "base") < 0.99:
                keep.add(name)
    return {k: 4*n for k, n in sizes.items() if k in keep}


def controls(root, measure=False):
    for mode, suite, sizes, rows in captures(root):
        selected = selection(suite, sizes, rows)
        dest = root / "longer" / mode / suite
        if measure:
            import timing
            dest.mkdir(parents=True)
            cpu = Path("/sys/fs/cgroup/cpu.stat")
            timing.SIZES = selected
            (dest / "pre").write_bytes(cpu.read_bytes())
            with (dest / "timing.jsonl").open("x") as out, redirect_stdout(out):
                timing.measure(root / "repeat" / mode / suite)
            (dest / "post").write_bytes(cpu.read_bytes())
        yield mode, suite, selected, block(dest, selected)


def table(root):
    print("# Google-generated kernel results\n")
    print("Median CPU ns per operation, including drop. Ratios above 1 favor pbrs.")
    print("The final column counts individual CPU pairs at or above 1.5× C upb.")
    print("Wall p99 is for a batch. [Inputs, sources and replay](README.md).")
    for mode, suite, sizes, runs in captures(root):
        print(f"\n## {mode.capitalize()} · {suite}\n")
        print("| Input | Batch | Prior Rust | pbrs | C upb | Prior / new | Repeat / new | C / new | C / new wall p99 | ≥1.5× |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for name, n in sizes.items():
            rows = [row for row in runs if row["case"] == name]
            cpu = " | ".join(f"{median(r[k][0] for r in rows)/(n * 256):,.1f}"
                             for k in ("base", "fast", "upb"))
            ratios = " | ".join(f"{ratio(rows, k):.3f}×" for k in ("base", "again", "upb"))
            hits = sum(2*r["upb"][0] >= 3*r["fast"][0] for r in rows)
            print(f"| {name} | {n} | {cpu} | {ratios} | {ratio(rows, 'upb', 2):.3f}× | {hits}/48 |")


if __name__ == "__main__":
    table(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE)
