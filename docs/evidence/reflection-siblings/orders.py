"""Run the same executables after exchanging input files, keeping batch sizes fixed."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

root = Path.cwd()
sys.path.insert(0, str(root))
from timing import orders, sample, SIDES

assert len(os.sched_getaffinity(0)) == 1, "use taskset -c CPU"
targets = ("several-15", "several-16")
allocation = {"malloc", "calloc", "realloc", "free"} | {
    f"__rustc::__{prefix}_{action}"
    for prefix in ("rust", "rdl")
    for action in ("alloc", "alloc_zeroed", "realloc", "dealloc")
}


def attribution(path, total):
    # Exclusive Ir only. Count a stack once if any of the recorded callers
    # is an allocation function. Includes final disposal of each vector.
    alloc = other = 0
    under = call = False
    for line in path.read_text().splitlines():
        if line.startswith("fn="):
            under = bool(allocation.intersection(line[3:].split("'")))
        if line.startswith("calls="):
            call = True
        if line and line[0].isdigit():
            if not call:
                _, n = line.split()
                if under:
                    alloc += int(n)
                else:
                    other += int(n)
            call = False
    assert alloc + other == total and alloc > 0
    return [alloc, other]


def read(name):
    return json.loads(Path(name + ".json").read_text())


original = {side: read(side) for side in SIDES}
summary = {}
for name, swap, cases in [
    ("original", (), targets),
    ("late", ("control-2-2", "child-words"), targets),
    ("first-15", ("empty", targets[0]), targets[:1]),
    ("first-16", ("empty", targets[1]), targets[1:]),
]:
    result = summary[name] = {"costs": {}, "times": {}}
    selected = {case + "/fresh": (swap[0] if case in swap else case) + "/fresh" for case in cases}
    if swap:
        os.chdir(root)
        work = root / name
        work.mkdir()
        for source in [Path("profile.py"), Path("cases.fds"), *root.glob("*.bin")]:
            shutil.copy(source, work / source.name)
        first, second = (s + ".bin" for s in swap)
        shutil.copy(first, work / second)
        shutil.copy(second, work / first)
        for side in SIDES:
            if side != "peer":
                for suffix in (".1", ".0", ".alloc"):
                    source = Path(side + suffix)
                    os.link(source, work / source)
        os.chdir(work)
        subprocess.run([sys.executable, "-B", "profile.py", *SIDES], check=True)
    for side in SIDES:
        costs = read(side)
        for key, row in costs.items():
            tag, op = key.split("/")
            real = (swap[1 - swap.index(tag)] if tag in swap else tag) + "/" + op
            assert [row[0], *row[2:]] == [original[side][real][i] for i in (0, 2, 3)]
        for case, key in selected.items():
            _, ir, req, size = costs[key]
            part = 2 * (1 + list(costs).index(key))
            split = attribution(Path(f"{side}.cg.{part}"), ir)
            result["costs"].setdefault(case, {})[side] = [ir, req, size, *split]
    if name == "late":
        for side in SIDES:
            shutil.copy(side + ".json", root / f"{side}-late.json")
    if swap:
        # One balanced block per extra order and build. The original 12
        # rounds per build are saved by timing.py.
        for debug in ("1", "0"):
            rounds = result["times"][debug] = []
            for order in list(orders())[:4]:
                run = {}
                for side in order:
                    rows = sample(side, debug)
                    run[side] = {case: rows[key] for case, key in selected.items()}
                rounds.append(run)
    print("checked", name, flush=True)
    (root / "orders.json").write_text(json.dumps(summary) + "\n")
