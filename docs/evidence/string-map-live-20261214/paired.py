"""Interleave matched before/after consumer processes on the same CPU."""
import argparse
import os
import random
from pathlib import Path
from statistics import median

from live import HERE, LINKS, OUTPUT, PARSE, WITH_WARMUP, WRITES, collect, key, load

BUILDS = ("base", "guarded")
CELLS = [(case, "parse") for case in PARSE] + [
    (case, str(n)) for case in OUTPUT for n in (WRITES, WITH_WARMUP)
]


def record(link, cpu):
    os.sched_setaffinity(0, {cpu})
    dirs = {b: Path(b) / link for b in BUILDS}
    hashes = {b: collect.hashes_at(folder) for b, folder in dirs.items()}
    rows = {key(case, n, "pbrs"): [] for case, n in CELLS}
    before = collect.throttled()
    for block in range(collect.BLOCKS):
        rng = random.Random(5205 + block // 2)
        order = list(rows)
        rng.shuffle(order)
        for name in order:
            builds = rng.sample(BUILDS, 2)
            pair = {}
            for b in builds[::-1 if block % 2 else 1]:
                cmd = [dirs[b] / "field.time", *collect.args(name), str(WRITES)]
                cpu_ns, wall_ns, x, y = collect.output(cmd).split(",")
                if x or y:
                    raise ValueError("unexpected allocation counters")
                pair[b] = [int(cpu_ns), int(wall_ns)]
            rows[name].append(pair)
    delta = None if before is None else collect.throttled() - before
    collect.save(f"paired-{link}", sha256=hashes, rows=rows, cpu=cpu, writes=WRITES, throttled=delta)


def show(folder):
    results = {key(case, n, "pbrs"): [] for case, n in CELLS}
    for link in LINKS:
        data = load(folder / f"paired-{link}.json.gz")
        controls = {b: load(folder / b / link / "times.json.gz") for b in BUILDS}
        if (data["rows"].keys() != results.keys() or data["writes"] != WRITES or any(
                data["sha256"][b] != saved["sha256"] or data["cpu"] != saved["cpu"]
                for b, saved in controls.items())):
            raise ValueError("mixed executables, cases or CPUs")
        print(link, "CPU", data["cpu"], "throttle events", data["throttled"])
        for name, pairs in data["rows"].items():
            if len(pairs) != collect.BLOCKS or any(
                    p.keys() != set(BUILDS) or any(len(t) != 2 or min(t) <= 0 for t in p.values())
                    for p in pairs):
                raise ValueError(f"incomplete CPU or elapsed samples for {name}")
            for clock in (0, 1):
                results[name].append(median(p["base"][clock]/p["guarded"][clock] for p in pairs))
    print("base / guarded, paired CPU and elapsed medians across links")
    for name, values in results.items():
        print(f"{name:39} {min(values):.3f}–{max(values):.3f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--collect", nargs=2, type=int)
    parser.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    if args.collect:
        for link, cpu in zip(LINKS, args.collect, strict=True):
            record(link, cpu)
    else:
        show(args.results)
