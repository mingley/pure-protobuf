"""Compare one complete 520-byte merge across pairs of generated consumers."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "packed-construction-20261211"), str(ROOT / "packed-nine-20261213")]
import measure
import tails

CASES = tuple(f"split{n}" for n in (1, 2, 4, 8, 16, 80))
RUNS = {"short": 15_000, "long": 60_000}


def configure(name):
    measure.CASES = dict.fromkeys(CASES, RUNS[name])
    measure.MODES = {"cpu": 16}
    if name == "short":
        measure.MODES.update(alloc=2, ir=2)


def capture(name):
    configure(name)
    measure.capture(Path(name + ".csv"), "trial")
    data = tails.capture(CASES, ".time")
    # Preserve all samples, sorted within each block for compression.
    for row in data["rows"]:
        row[-1].sort()
    with gzip.GzipFile(name + "-tails.json.gz", "xb", mtime=0) as f:
        f.write(json.dumps(data, separators=(",", ":")).encode())


def pairs(path):
    times = {}
    with gzip.open(path, "rt", newline="") as f:
        for row in csv.DictReader(f):
            if row["mode"] == "cpu":
                key = row["case"], row["peer"], row["variant"], int(row["block"])
                times[key] = int(row["cpu_ns"]), int(row["wall_ns"])

    def ratio(left, right, control=None):
        blocks = range(measure.MODES["cpu"])

        def numerator(i, j):
            value = times[left + (i,)][j]
            return value if control is None else min(value, times[control + (i,)][j])

        return tuple(median(numerator(i, j) / times[right + (i,)][j] for i in blocks) for j in (0, 1))

    print("Paired medians per 520 bytes, CPU then elapsed. The faster Prost control is per block.")
    print("case     base Prost/pbrs    pbrs group/80     Prost group/80   XOR/base pbrs   XOR/base Prost   faster Prost/pbrs")
    for c in CASES:
        native, prost = (c, "pbrs", "base"), (c, "prost", "base")
        ratios = [ratio(prost, native)]
        ratios.extend(ratio(src, ("split80", src[1], "base")) for src in (native, prost))
        ratios.extend(ratio((c, src[1], "new"), src) for src in (native, prost))
        ratios.append(ratio(prost, native, control=(c, "prost", "new")))
        print(f"{c:8}", *(" ".join(f"{x:7.4f}" for x in pair) for pair in ratios))


def replay(folder):
    cpus = []
    hashes = {}
    for name in RUNS:
        configure(name)
        prefix = folder / name
        meta = json.loads(prefix.with_suffix(".json").read_text())
        with gzip.open(folder / (name + "-tails.json.gz")) as f:
            latency = json.load(f)
        if name == "short":
            hashes = meta["sha256"]
            files = {f"{b}.{m}" for b in tails.BUILDS for m in ("time", "alloc")}
            if set(hashes) != files or len(set(hashes.values())) != len(files):
                raise ValueError("expected four distinct executables")
        if (meta["sha256"] != hashes or meta["cpu"] != latency["cpu"]
                or latency["sha256"] != {b: hashes[b + ".time"] for b in tails.BUILDS}):
            raise ValueError("inconsistent captures")
        cpus.append(meta["cpu"])
        print(prefix, "CPU", cpus[-1], "throttles", meta["cgroup_delta"].get("nr_throttled", "?"))
        path = prefix.with_suffix(".csv.gz")
        measure.report(path)
        pairs(path)
        tails.report(latency, CASES)
    if cpus[0] == cpus[1]:
        raise ValueError("repeat on a second CPU")
    return cpus, set(hashes.values())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", choices=RUNS)
    args = parser.parse_args()
    if args.capture:
        capture(args.capture)
    else:
        print("base = pinned main, trial/new = held XOR build, times per 520-byte sequence")
        first, second = map(replay, (Path("normal"), Path("shuffled")))
        if first[0] != second[0] or first[1] & second[1]:
            raise ValueError("expected two distinct layouts on the same CPUs")
