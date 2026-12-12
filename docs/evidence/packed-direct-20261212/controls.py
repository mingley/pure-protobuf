"""Double-check first and repeated writes with larger windows and small vectors."""
import argparse
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import tempfile

# Freshly built positive control, then parsed and repeated cases from the screen.
WINDOWS = [
    (1_250_000, "built", "first", "reuse"),
    (250_000, "built", "repeat", "reuse"),
    (262_144, "built", "repeat", "reuse"),
    (1_310_720, "built", "repeat", "owned"),
    (250_000, "parsed", "first", "owned"),
    (250_000, "parsed", "first", "reuse"),
    (1_310_720, "parsed", "first", "reuse"),
    (1_250_000, "parsed", "repeat", "reuse"),
]
SMALL = [(n, source, phase, sink)
         for n in (16, 256)
         for source, phase in (("built", "fresh"), ("built", "first"), ("built", "repeat"),
                               ("parsed", "first"), ("parsed", "repeat"))
         for sink in ("owned", "reuse")]


def command(case, version, count):
    n, source, phase, sink = case
    exe, peer = ("base", "prost") if version == "prost" else (version, "pbrs")
    return [f"./{exe}.cpu", peer, source, phase, sink, str(n), str(count)]


def instructions(log, case, version):
    counts = []
    for count in (100, 200):
        subprocess.run(["valgrind", "--quiet", "--tool=callgrind",
                        f"--callgrind-out-file={log}", *command(case, version, count)],
                       check=True, stdout=subprocess.DEVNULL)
        total, = [int(line.split()[1]) for line in log.read_text().splitlines()
                  if line.startswith("summary:")]
        counts.append(total)
    return counts


def capture(path):
    if any(k.startswith("MALLOC_") or k in ("GLIBC_TUNABLES", "LD_PRELOAD") for k in os.environ):
        raise SystemExit("remove allocator overrides")
    rng = random.Random(1403)
    results = {"windows": [{"case": c, "samples": []} for c in WINDOWS], "small": []}
    work = results["windows"].copy()
    for i in range(16):
        rng.shuffle(work)
        for row in work:
            case = row["case"]
            writes = 160 * 1024**2 // (4 * case[0])
            sample = {}
            for version in (["base", "trial"] if i % 2 == 0 else ["trial", "base"]):
                cpu, wall, calls, size = map(int, subprocess.check_output(command(case, version, writes)).split(b","))
                if calls or size:
                    raise ValueError("unexpected counters")
                sample[version] = [cpu, wall]
            row["samples"].append(sample)
    # Subtract fixed startup cost. Retain construction, clocks and byte checks.
    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "cost"
        for case in SMALL:
            entry = {"case": case}
            for version in ("base", "trial", "prost"):
                entry[version] = instructions(log, case, version)
            results["small"].append(entry)
    with path.open("x") as file:
        json.dump(results, file, separators=(",", ":"))
        file.write("\n")


def report(path):
    data = json.loads(path.read_text())
    print("case | median base/trial CPU, wall | trial CPU losses/16")
    for case, row in zip(WINDOWS, data["windows"], strict=True):
        if tuple(row["case"]) != case or len(row["samples"]) != 16:
            raise ValueError(case)
        ratios = []
        for col in range(2):
            values = []
            for pair in row["samples"]:
                b, t = pair["base"][col], pair["trial"][col]
                if min(b, t) <= 0:
                    raise ValueError(pair)
                values.append(b / t)
            ratios.append(values)
        print(*case, *(f"{median(r):.3f}" for r in ratios), sum(v < 1 for v in ratios[0]))
    print("case | whole-iteration instructions base, trial, Prost, trial vs base")
    for case, row in zip(SMALL, data["small"], strict=True):
        b, t, r = [(row[p][1] - row[p][0]) / 100 for p in ("base", "trial", "prost")]
        if tuple(row["case"]) != case or min(b, t, r) <= 0:
            raise ValueError(case)
        print(*case, f"{b:.2f} {t:.2f} {r:.2f} {t/b-1:+.2%}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.run:
        capture(args.path)
    report(args.path)
