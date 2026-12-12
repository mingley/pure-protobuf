"""Compare identical writes with and without storage for a cleared sibling."""
import argparse
import json
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-empty-20261212"))
import comparison
import screen

CASES = ["edit", "edit-kept", "edit-mixed"]
screen.ROWS.extend(f"{shape}:{out}" for shape in ("kept", "edit-kept") for out in ("reuse", "owned"))


def measure(labels, rounds, batches):
    data = screen.pairs(labels, rounds, batches)
    samples = {key: {v: [] for v in labels} for key in CASES}
    rng = random.Random(1405)
    for i in range(rounds):
        for key in rng.sample(CASES, len(CASES)):
            for v in labels[i % len(labels):] + labels[:i % len(labels)]:
                cmd = screen.command(v, key + ":phases", batches)
                cpu = [list(map(int, line.split(b","))) for line in subprocess.check_output(cmd).splitlines()]
                if len(cpu) != 2 or any(len(t) != 4 or t[2:] != [0, 0] for t in cpu):
                    raise ValueError(cpu)
                samples[key][v].append([t[:2] for t in cpu])
    data["phases"] = samples
    data["versions"] = {v: screen.profile(v) for v in labels}
    for key in CASES:
        for v in labels:
            cmd = screen.command(v, key + ":phases", 8, "alloc")
            counts = [list(map(int, line.split(b","))) for line in subprocess.check_output(cmd).splitlines()]
            data["versions"][v].setdefault("phase_allocs", {})[key] = [t[2:] for t in counts]
    return data


def report(data):
    screen.report(data)
    if "phases" not in data:
        return
    print("case build | size CPU ns, elapsed ns, allocations, bytes | write CPU ns, elapsed ns, allocations, bytes")
    for key in CASES:
        group = data["phases"][key]
        if set(group) != set(data["versions"]):
            raise ValueError(key)
        for name, rows in group.items():
            costs = data["versions"][name]["phase_allocs"][key]
            if (len(rows) != data["rounds"] or len(costs) != 2
                    or any(len(a) != 2 or min(a) < 0 for a in costs)
                    or any(len(r) != 2 or any(len(t) != 2 or min(t) <= 0 for t in r) for r in rows)):
                raise ValueError((name, key))
            out = []
            for phase in (0, 1):
                cpu, wall = [median(r[phase][j] for r in rows) / (data["batches"] * screen.BATCH) for j in (0, 1)]
                calls, size = [n / (8 * screen.BATCH) for n in costs[phase]]
                out.append(f"| {cpu:.2f} {wall:.2f} {calls:g} {size:g}")
            print(key, name, *out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", nargs="+", choices=["base", "trial", "prost"])
    parser.add_argument("--controls", action="store_true", help="replay the earlier 20 controls")
    parser.add_argument("--reuse", type=Path, help="time public writes only, using the profiles from this file")
    parser.add_argument("--rounds", type=int, default=12)
    parser.add_argument("--batches", type=int, default=2000)
    args = parser.parse_args()
    if args.controls:
        comparison.LABELS = ("base", "trial", "prost")
        if args.capture:
            if tuple(args.capture) != comparison.LABELS or args.path.exists():
                parser.error("use --capture base trial prost and a new output path")
            comparison.capture(args.path)
        comparison.report(args.path)
        sys.exit(0)
    if args.capture:
        if (min(args.rounds, args.batches) < 1 or "base" not in args.capture or args.path.exists()
                or len(args.capture) != len(set(args.capture))):
            parser.error("use positive counts, unique versions including base and a new output path")
        if args.reuse:
            profiles = json.loads(args.reuse.read_text())["versions"]
            data = screen.pairs(args.capture, args.rounds, args.batches)
            data["versions"] = {v: profiles[v] for v in args.capture}
        else:
            data = measure(args.capture, args.rounds, args.batches)
        with args.path.open("x") as f:
            json.dump(data, f, separators=(",", ":"))
            f.write("\n")
    report(json.loads(args.path.read_text()))
