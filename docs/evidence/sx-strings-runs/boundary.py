"""Profile real generated decoders at the repeated-string run boundary."""
from concurrent.futures import ThreadPoolExecutor
from itertools import product
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

COUNTS = (1, 2, 4, 5, 8, 32, 63, 64, 65, 128)
WIDTHS = (0, 1, 8, 23, 25, 80, "mixed", 128)
SOURCES = ("slice", "shared")
ROLES = ("base", "trial")
CASES = list(product(COUNTS, WIDTHS, SOURCES))
BATCH = 8


def frame(n, width):
    out = bytearray()
    for i in range(n):
        size = (0, 1, 25, 80)[i % 4] if width == "mixed" else width
        out.extend([10, size] if size < 128 else [10, 128, 1])
        out.extend(b"a" * size)
    return out


def invoke(folder, exe, data, mode, n, *prefix):
    cmd = [*prefix, folder / exe, data, "sx", mode, str(n), str(BATCH), "pbrs"]
    return list(map(int, subprocess.check_output(cmd, text=True).split()))


def cost(root, case):
    n, width, source = case
    with TemporaryDirectory() as temp:
        data = Path(temp)
        (data / "strings.pb").write_bytes(frame(n, width))
        observed = {}
        for role in ROLES:
            folder = root / ("prior" if role == "base" else role)
            live = invoke(folder, "count", data, source + "-live", 1)
            req, size, total = invoke(folder, "count", data, source + "-drop", 4)
            trace = data / "drop.cg"
            invoke(folder, "time", data, source + "-drop", 8, "valgrind",
                   "--tool=callgrind", "--quiet", "--collect-atstart=no",
                   "--toggle-collect=*record_window", f"--callgrind-out-file={trace}")
            ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
            observed[role] = [*live, req, size, total, ir]
    return [*case, observed]


def replay(root):
    results = root / "boundary.jsonl"
    changes = []
    for case, row in zip(CASES, map(json.loads, results.read_text().splitlines()), strict=True):
        *key, values = row
        if case != tuple(key) or tuple(values) != ROLES:
            raise ValueError(row)
        old, new = values.values()
        if (len(old) != 7 or len(new) != 7 or old[:-1] != new[:-1]
                or old[-2] != 4 * BATCH or old[-1] <= 0 or new[-1] <= 0):
            raise ValueError(row)
        delta = new[-1] / old[-1] - 1
        changes.append(delta)
        print(*key, f"{old[-1]/(8*BATCH):.2f}", f"{new[-1]/(8*BATCH):.2f}", f"{delta:.2%}")
    print(len(changes), "controls,", sum(x > 0.01 for x in changes),
          "regressions, worst change", f"{max(changes):.2%}")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "profile":
        root = Path(sys.argv[2])
        with (root / "boundary.jsonl").open("x") as out, ThreadPoolExecutor(2) as pool:
            for record in pool.map(lambda x: cost(root, x), CASES):
                print(json.dumps(record), file=out, flush=True)
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
    else:
        raise SystemExit("boundary.py [RESULTS] or boundary.py profile RESULTS")
