"""Compare size queries with zero, one or 1,024 calls inside each timed block."""
from hashlib import sha256
from itertools import permutations
import json
import os
from pathlib import Path
import random
from statistics import median
from subprocess import check_output
import sys

CALLS = 65536
CASES = ("varint", "negative-first", "long-pair", "suffix-wide", "mixed-256",
         "f2-256", "empty", "all")
ROLES = ("base", "repeat", "final")
MODES = [(name, mode) for name in CASES for mode in ("single", "batch")]
MODES.extend([("empty", "clock"), ("varint", "original")])


def jobs():
    rows = [(case, mode, order) for case, mode in MODES for order in permutations(ROLES)]
    random.Random(20261216).shuffle(rows)
    return rows


def executable(root, name, mode, role):
    folder = root / "scalar" if name == "all" else root
    arm = "base" if role == "repeat" else role
    return folder / arm / ("time" if mode == "original" else "control")


def throttles():
    info = Path("/sys/fs/cgroup/cpu.stat")
    return int(dict(line.split() for line in info.read_text().splitlines())["nr_throttled"])


def measure(root):
    cpu, = os.sched_getaffinity(0)
    binary = {executable(root, *key, arm) for key in MODES for arm in ROLES}
    hashes = {str(path.relative_to(root)): sha256(path.read_bytes()).hexdigest()
              for path in sorted(binary)}
    start = throttles()
    rows = []
    for case, mode, order in jobs():
        times = {}
        for role in order:
            exe = executable(root, case, mode, role)
            source = exe.parent.parent / "data" / case
            params = {"clock": (CALLS, 0), "original": ("size", CALLS),
                      "single": (CALLS, 1), "batch": (CALLS // 1024, 1024)}[mode]
            times[role] = list(map(int, check_output([exe, source, *map(str, params)]).split()))
        rows.append([case, mode, times])
    print(json.dumps(dict(cpu=cpu, calls=CALLS, hashes=hashes, throttles=throttles()-start, rows=rows),
                     separators=(",", ":")))


def report(path):
    data = json.loads(path.read_text())
    hashes = data["hashes"]
    expected = {str(executable(Path("."), *k, a)) for k in MODES for a in ROLES}
    assert set(hashes) == expected and data["calls"] == CALLS and data["throttles"] == 0
    assert len(set(hashes.values())) == len(expected)
    assert all(len(h) == 64 and bytes.fromhex(h) for h in hashes.values())
    for (case, mode, row), job in zip(data["rows"], jobs(), strict=True):
        assert (case, mode, tuple(row)) == job
        for cpu, p50, p99 in row.values():
            assert 0 < cpu and 0 < p50 <= p99
    print(path.stem, "CPU", data["cpu"], "median CPU ns, paired A/A and A/B, p50 wall ns")
    for name, kind in MODES:
        rows = [row for case, mode, row in data["rows"] if (case, mode) == (name, kind)]
        print(name, kind,
              *(round(median(r[a][0] for r in rows)/CALLS, 1) for a in ROLES),
              *(round(median(r["base"][0]/r[a][0] for r in rows), 3) for a in ROLES[1:]),
              *(round(median(r[a][1] for r in rows)/(1024 if kind == "batch" else 1), 1)
                for a in ROLES))
    return data


if __name__ == "__main__":
    if sys.argv[1:2] == ["--capture"]:
        measure(Path(sys.argv[2]))
    else:
        folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent
        a, b, c, d = [report(folder / (run + ".json")) for run in ("a2", "b2", "b1", "a1")]
        assert a["cpu"] == b["cpu"] != c["cpu"] == d["cpu"]
        assert a["hashes"] == d["hashes"] and b["hashes"] == c["hashes"]
        assert not set(a["hashes"].values()) & set(b["hashes"].values())
