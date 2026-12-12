"""Profile the public generated API, including absence checks and exact output."""
import argparse
import itertools
import json
from pathlib import Path
import random
from statistics import median
import subprocess
import tempfile

CASES = ["empty", "cleared", "cold", "one", "wide", "mixed", "edit", "edit-mixed"]
ROWS = [f"{case}:{sink}" for case, sink in itertools.product(CASES, ("reuse", "owned"))]
BATCH = 64


def command(label, key, batches, mode="cpu"):
    binary, peer = ("base", "prost") if label == "prost" else (label, "pbrs")
    return [f"./{binary}.{mode}", "small", peer, *key.split(":"), str(batches)]


def costs(label, key, log, batches):
    subprocess.run(["valgrind", "--quiet", "--tool=callgrind", "--compress-strings=no",
                    "--compress-pos=no", f"--callgrind-out-file={log}",
                    *command(label, key, batches)], check=True, stdout=subprocess.DEVNULL)
    totals = {"ir": 0, "wide_calls": 0, "fixed_calls": 0}
    callee = None
    for line in log.read_text().splitlines():
        if line.startswith("summary:"):
            totals["ir"] = int(line.split()[1])
        if line.startswith("cfn="):
            callee = None
            if line.endswith("::packed_wide_varint_bytes"):
                callee = "wide_calls"
            elif line.endswith(("::packed_bytes", "::packed_values_bytes")) and ("::Fixed" in line or "::Ieee" in line):
                callee = "fixed_calls"
        if line.startswith("calls=") and callee:
            totals[callee] += int(line.split()[0].split("=")[1])
            callee = None
    if not totals["ir"]:
        raise ValueError("no instruction count")
    return totals


def profile(label):
    name = "base" if label == "prost" else label
    sections = subprocess.check_output(["size", "-A", f"{name}.cpu"], text=True)
    text, = [int(row.split()[1]) for row in sections.splitlines() if row.startswith(".text ")]
    rows = {}
    with tempfile.TemporaryDirectory() as folder:
        for key in ROWS:
            counts = [costs(label, key, Path(folder) / "cost", n) for n in (8, 16)]
            _, _, calls, size = map(int, subprocess.check_output(command(label, key, 8, "alloc")).split(b","))
            rows[key] = dict(costs=counts, calls=calls, bytes=size)
    return {"text": text, "rows": rows}


def pairs(labels, rounds, batches):
    rng = random.Random(1404)
    work = ROWS.copy()
    results = {key: {label: [] for label in labels} for key in ROWS}
    for i in range(rounds):
        rng.shuffle(work)
        seq = labels[i % len(labels):] + labels[:i % len(labels)]
        for key in work:
            for label in seq:
                raw = subprocess.check_output(command(label, key, batches))
                cpu, wall, calls, size = map(int, raw.split(b","))
                if calls or size or min(cpu, wall) <= 0:
                    raise ValueError(raw)
                results[key][label].append([cpu, wall])
    return dict(rounds=rounds, batches=batches, timings=results)


def report(data):
    versions = data["versions"]
    if (set(data["timings"]) != set(ROWS) or "base" not in versions
            or min(data["rounds"], data["batches"]) < 1
            or any(set(v["rows"]) != set(ROWS) or v["text"] <= 0 for v in versions.values())):
        raise ValueError("incomplete coverage")
    print("binary .text bytes", {k: v["text"] for k, v in versions.items()})
    print("case build | instructions, wide calls, fixed calls | allocs, bytes | CPU ns, wall ns, paired base/build CPU, wall, CPU losses")
    comparisons = []
    for key in ROWS:
        measured = data["timings"][key]
        if set(measured) != set(versions):
            raise ValueError(key)
        for name, v in versions.items():
            item = v["rows"][key]
            a, b = item["costs"]
            ir, wide, fixed = [(b[k] - a[k]) / (8 * BATCH) for k in ("ir", "wide_calls", "fixed_calls")]
            calls, size = [item[k] / (8 * BATCH) for k in ("calls", "bytes")]
            samples = measured[name]
            if (len(samples) != data["rounds"] or min(wide, fixed, calls, size) < 0
                    or ir <= 0 or any(len(t) != 2 or min(t) <= 0 for t in samples)):
                raise ValueError((key, name))
            cpu, wall = [median(t[j] for t in samples) / (data["batches"] * BATCH) for j in (0, 1)]
            ratio, elapsed = [median(x[j] / y[j] for x, y in zip(measured["base"], samples, strict=True))
                              for j in (0, 1)]
            losses = sum(x[0] < y[0] for x, y in zip(measured["base"], samples, strict=True))
            print(key, name, f"| {ir:.2f} {wide:g} {fixed:g} | {calls:g} {size:g} |",
                  f"{cpu:.2f} {wall:.2f} {ratio:.3f} {elapsed:.3f} {losses}")
        if "prost" in versions:
            pairs = [(p[0]/b[0], p[1]/b[1]) for b, p in zip(measured["base"], measured["prost"], strict=True)]
            wins = sum(min(pair) >= 3 for pair in pairs)
            comparisons.append((key, median(t[0] for t in pairs), median(t[1] for t in pairs), wins))
    if comparisons:
        print("case | paired Prost/base CPU, wall, pairs at least 3x on both")
        for key, cpu, wall, wins in comparisons:
            print(key, f"| {cpu:.3f} {wall:.3f} {wins}/{data['rounds']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--capture", nargs="+", choices=["base", "guard", "direct", "both", "split", "prost"])
    parser.add_argument("--reuse-profiles", type=Path)
    parser.add_argument("--rounds", type=int, default=8)
    parser.add_argument("--batches", type=int, default=2000)
    args = parser.parse_args()
    if args.capture:
        if (min(args.rounds, args.batches) < 1 or "base" not in args.capture
                or len(set(args.capture)) != len(args.capture) or args.file.exists()):
            parser.error("use a new output, positive counts and unique versions including base")
        cached = {}
        if args.reuse_profiles:
            cached = json.loads(args.reuse_profiles.read_text())["versions"]
        results = pairs(args.capture, args.rounds, args.batches)
        results["versions"] = {name: cached.get(name) or profile(name) for name in args.capture}
        with args.file.open("x") as output:
            json.dump(results, output, separators=(",", ":"))
            output.write("\n")
    report(json.loads(args.file.read_text()))
