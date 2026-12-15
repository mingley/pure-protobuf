"""Hold argv[0] constant and rotate all process orders, including A/A."""
from itertools import permutations, product
import json, os, sys, subprocess
from pathlib import Path
from statistics import median
from collections import defaultdict

CELLS = list(product(("sparse-u", "sparse"), ("slice-clone", "slice-read"), (1, 12)))
NAMES = ("base", "repeat", "trial", "ordered")
FILENAME = "equal.jsonl"
SINGLE, BATCH = 40001, 4001

# Both final sessions had higher p99 medians on these cells, or
# higher paired p99 changes, or a paired CPU or p50 loss over 1%.
# Include the matching shared writes for the 1,024-byte cases.
FOLLOW_UP = [
    ("sx", "slice-clone", 4),
    ("ascii", "shared-write", 4),
    ("utf8", "shared-clone", 4),
    ("dense", "slice-drop", 1),
    ("dense", "slice-edit", 12),
    ("dense", "shared-read", 12),
    ("dense", "slice-write", 12),
    ("dense", "shared-write", 12),
    ("dense-u", "slice-edit", 12),
    ("dense-u", "slice-keep", 12),
    ("dense-u", "shared-clone", 12),
    ("dense-u", "shared-edit", 12),
    ("dense-u", "slice-write", 12),
    ("dense-u", "shared-write", 12),
    ("sparse", "shared-drop", 12),
    ("sparse", "shared-read", 12),
    ("sparse", "shared-clone", 12),
    ("sparse", "shared-write", 12),
    ("sparse-u", "slice-drop", 1),
    ("sparse-u", "slice-write", 12),
    ("sparse-u", "slice-edit", 12),
    ("sparse-u", "shared-drop", 12),
]


def order():
    for i, roles in enumerate(permutations(NAMES)):
        for j in range(len(CELLS)):
            yield i, *CELLS[(i + j) % len(CELLS)], roles


def collect(root):
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("pin to CPU 0")
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    with (root / FILENAME).open("x") as out:
        for i, case, op, batch, roles in order():
            n = SINGLE if batch == 1 else BATCH
            cmd = ["strings-probe", data, case, op, str(n), str(batch), "pbrs"]
            result = {}
            for role in roles:
                exe = root / ("base" if role == "repeat" else role) / "time"
                if FILENAME == "common.jsonl":
                    exe = root / "common/time"
                    cmd[-1] = "base" if role in ("base", "repeat") else "pbrs"
                raw = subprocess.check_output(cmd, executable=exe, text=True)
                result[role] = list(map(int, raw.split()))
            print(json.dumps([i, case, op, batch, result]), file=out, flush=True)


def replay(root):
    cells = defaultdict(list)
    with (root / FILENAME).open() as f:
        for line, expected in zip(f, order(), strict=True):
            i, case, op, batch, result = json.loads(line)
            if (i, case, op, batch, tuple(result)) != expected:
                raise ValueError(line)
            row = {}
            for role, (cpu, p50, p99, size, n) in result.items():
                if (batch != size or n != (SINGLE if batch == 1 else BATCH)
                        or not cpu > 0 or not 0 < p50 <= p99):
                    raise ValueError(line)
                row[role] = cpu / (n * batch), p50 / batch, p99 / batch
            cells[case, op, batch].append(row)
    for key, pairs in sorted(cells.items()):
        print(*key)
        for role in NAMES:
            medians = [median(p[role][i] for p in pairs) for i in range(3)]
            print(role, *(f'{v:.2f}' for v in medians), end=' ')
            if role != 'base':
                for i in range(3):
                    q = [p[role][i] / p['base'][i] for p in pairs]
                    print(f'{median(q)-1:+.2%}', sum(r < 1 for r in q), end=' ')
            print()


if __name__ == '__main__':
    if sys.argv[1:2] == ["--final"]:
        del sys.argv[1]
        CELLS = FOLLOW_UP
        FILENAME = "final.jsonl"
        SINGLE, BATCH = 10001, 2001
    elif sys.argv[1:2] in (["--writes"], ["--common"]):
        FILENAME = sys.argv.pop(1)[2:] + ".jsonl"
        if FILENAME == "common.jsonl":
            NAMES = ("base", "repeat", "new", "new_repeat")
        CELLS = list(product(("dense", "dense-u"),
                             ("slice-write", "shared-write"), (1, 12, 128)))
        SINGLE, BATCH = 40001, 1001
    if len(sys.argv) == 3 and sys.argv[1] == 'run':
        collect(Path(sys.argv[2]))
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
    else:
        raise SystemExit("equal.py [--final|--writes|--common] [RESULTS] or equal.py [--final|--writes|--common] run RESULTS")
