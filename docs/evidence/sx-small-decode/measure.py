"""Paired local diagnostics for the SX Small fixture, separate from SX scoring."""
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from statistics import median

BUILDS = ("one", "two")
PEERS = ("pbrs", "prost")
CASES = ("sx", "len23", "len24", "frame33", "frame34")
CELLS = [(case, mode) for case in CASES
         for mode in ("slice-drop", "shared-drop", "slice-read", "shared-read")
         if case == "sx" or mode.endswith("drop")]
BATCH = 256
REPEATS = 401


def schedule():
    for block in range(6):
        for index in range(len(CELLS)):
            cell = (index + 5 * block) % len(CELLS)
            case, mode = CELLS[cell]
            # Balance which build runs first independently of peer order.
            first = (cell + block // 3) % 2
            for build in BUILDS[::-1] if first else BUILDS:
                yield block, build, case, mode, PEERS[::-1] if block % 2 else PEERS


def run(*args):
    return list(map(int, subprocess.check_output(args, text=True).split()))


def collect(work, out):
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("run with taskset -c 0, like run-codec.sh")
    for build in BUILDS:
        for name in ("time", "count"):
            subprocess.run([work / build / name, data, "check"], check=True)
    with (out / "times.jsonl").open("x") as f:
        for block, build, case, mode, order in schedule():
            times = {p: run(work / build / "time", data, p, mode, str(REPEATS), case)
                     for p in order}
            print(json.dumps([block, build, case, mode, times]), file=f)
    with (out / "costs.jsonl").open("x") as f:
        for build in BUILDS:
            folder = work / build
            for case, mode in CELLS:
                for peer in PEERS:
                    args = [data, peer, mode]
                    counts = run(folder / "count", *args, "4", case)
                    trace = folder / f"{peer}-{case}-{mode}.cg"
                    subprocess.run([
                        "valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                        "--toggle-collect=*record_window", "--compress-pos=no",
                        "--compress-strings=no", "--separate-callers=32",
                        f"--callgrind-out-file={trace}", folder / "time", *args, "8", case,
                    ], check=True, stdout=subprocess.DEVNULL)
                    ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
                    print(json.dumps([build, case, mode, peer, counts, ir]), file=f, flush=True)


def rows(path):
    return map(json.loads, path.read_text().splitlines())


def replay(folder):
    sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "bench/sx"))
    from report import compare, read

    for build in BUILDS:
        for first in PEERS:
            name = f"{build}-{first}"
            samples = read((folder / f"{name}.jsonl").read_text().splitlines(), "rust")
            for rep in "123":
                order = [k[2] for k in samples if k[3] == rep]
                if order != [first] * 10 + [PEERS[1 - PEERS.index(first)]] * 10:
                    raise ValueError(f"wrong driver order in {name}")
            scores = list(compare(samples, "rust"))
            print(name, "medians", sum(r[2] < r[4] for r in scores),
                  "repeats", sum(r[5] for r in scores), "Small decode")
            for peer in PEERS:
                print(peer, *(samples["small", "decode", peer, rep] for rep in "123"))
            print("Prost / pbrs", *(f"{r[4]/r[2]:.3f}" for r in scores))

    times = {}
    for expected, row in zip(schedule(), rows(folder / "times.jsonl"), strict=True):
        block, build, case, mode, result = row
        if (block, build, case, mode, tuple(result)) != expected:
            raise ValueError(f"unexpected timing row {row}")
        for peer, values in result.items():
            cpu, p50, p99, batch, n = values
            if (any(type(x) is not int or x <= 0 for x in values) or p50 > p99
                    or (batch, n) != (BATCH, REPEATS)):
                raise ValueError(f"invalid timing {row}")
            times.setdefault((build, case, mode, peer), []).append(
                (cpu / (batch * n), p50 / batch, p99 / batch))

    seen = set()
    print("build case mode peer requests bytes Ir CPU p50 p99   min..max p50   wins(cpu,p50,p99)")
    for build, case, mode, peer, counts, ir in rows(folder / "costs.jsonl"):
        calls, size, n = counts
        if (any(type(x) is not int or x < 0 for x in [*counts, ir]) or not ir
                or n != 4 * BATCH or calls % n or size % n):
            raise ValueError(f"invalid profile {counts} {ir}")
        key = (build, case, mode, peer)
        sample = times[key]
        other = times[build, case, mode, PEERS[1 - PEERS.index(peer)]]
        wins = [sum(a[i] < b[i] for a, b in zip(sample, other, strict=True)) for i in range(3)]
        mid = [x[1] for x in sample]
        print(*key, calls // n, size // n, f"{ir/(8*BATCH):.2f}",
              *(f"{median(col):.2f}" for col in zip(*sample)),
              f"{min(mid):.2f}..{max(mid):.2f}", *wins)
        if key in seen:
            raise ValueError(f"duplicate profile {key}")
        seen.add(key)
    if times.keys() != seen:
        raise ValueError("missing profiles")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "collect":
        collect(Path(sys.argv[2]), Path(sys.argv[3]))
    elif len(sys.argv) > 2:
        raise SystemExit("measure.py [SAMPLES] or measure.py collect WORK OUTPUT")
    replay(Path(sys.argv[-1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
