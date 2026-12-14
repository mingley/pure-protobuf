"""Replay paired measurements. Capture mode requires the two PK-18u builds."""
import gzip
import itertools
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "reflection-packed-read"))
from report import CASES  # same labels and time columns as the two constituent captures

PROGRAMS = {"old": ("./before/clocked", "pbrs"), "new": ("./clocked", "pbrs"),
            "peer": ("./clocked", "reflect")}


def blocks():
    for cases in (CASES, CASES[::-1]):
        for order in itertools.permutations(PROGRAMS):
            yield order, cases


def stats():
    lines = Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines()
    return dict((k, int(v)) for k, v in map(str.split, lines))


def capture():
    records = {"start": stats(), "pairs": []}
    for order, cases in blocks():
        block = {}
        for name in order:
            binary, reader = PROGRAMS[name]
            rows = subprocess.check_output([binary, "time", reader, *cases], text=True).splitlines()
            block[name] = {k: list(map(int, vals)) for k, *vals in map(str.split, rows)}
        records["pairs"].append(block)
    records["end"] = stats()
    Path("paired.json.gz").write_bytes(gzip.compress(json.dumps(records).encode(), mtime=0))


def read(path):
    return json.loads(gzip.decompress(path.read_bytes()))


def show(folder):
    before, after = (read(folder / run / "data.json.gz") for run in ("before", "after"))
    for key, value in before["sha256"].items():
        if key not in ("clocked", "metered"):
            assert after["sha256"][key] == value
    for key in ("versions", "affinity", "cpu", "quota", "sizes"):
        assert before[key] == after[key]
    costs = [before["cost"]["pbrs"], after["cost"]["pbrs"], after["cost"]["reflect"]]
    data = read(folder / "paired.json.gz")
    pairs = data["pairs"]
    for (order, cases), pair in zip(blocks(), pairs, strict=True):
        assert tuple(pair) == order
        for name in order:
            assert list(pair[name]) == cases
            for key, (size, n, cpu, wall, p50, p99) in pair[name].items():
                assert all(c[key]["bytes"] == size for c in costs)
                assert n == min(80000, max(1500, 2_000_000 // (size + 16)))
                assert cpu > 0 and wall > 0 and 0 < p50 <= p99

    print(before["source"], "->", after["source"], "throttled µs",
          data["end"]["throttled_usec"] - data["start"]["throttled_usec"])
    print("old / new / prost-reflect, time in ns, final ratios compare CPU per message")
    print("case       change Ir    CPU               elapsed           p50               p99               Ir                    requests  requested bytes     old/new  peer/new")
    for k in CASES:
        def joined(values):
            return "/".join(str(round(x)) for x in values)
        def clock(name, col):
            rows = [pair[name][k] for pair in pairs]
            return median(r[col] / (r[1] if col in (2, 3) else 1) for r in rows)
        def ratio(name):
            return median(p[name][k][2] / p["new"][k][2] for p in pairs)
        clocks = [joined(clock(name, col) for name in PROGRAMS) for col in range(2, 6)]
        ir = [sum(c[k]["ir_256"].values()) / 256 for c in costs]
        requests, requested = [joined(c[k][f] for c in costs) for f in ("requests", "requested")]
        print(f"{k:10} {100 * (ir[1] / ir[0] - 1):+7.2f}%    ",
              *(f"{c:17}" for c in clocks), f"{joined(ir):21} {requests:9} {requested:19}",
              f"{ratio('old'):7.3f} {ratio('peer'):7.3f}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture()
        show(Path.cwd())
    else:
        show(HERE)
