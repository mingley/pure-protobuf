"""Compare the prior and current pbrs runtimes on the PK-33h probe."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from itertools import product
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-record-decode").resolve()))
from measure import CELLS, SHAPES, SOURCES, order, rows, samples

ROLES = ("base", "trial")


def invoke(root, role, binary, case, mode, n, *prefix):
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    exe = root / role / binary
    args = [exe, data, case, mode, str(n), "pbrs"]
    if prefix:
        raw = subprocess.check_output([*prefix, *args], text=True)
    else:
        args[0] = "large-probe"
        raw = subprocess.check_output(args, executable=exe, text=True)
    return list(map(int, raw.split()))


def profile(root):
    with (root / "live.jsonl").open("x") as out:
        for c, s in product(SHAPES, SOURCES):
            v = {r: invoke(root, r, "count", c, s + "-live", 1) for r in ROLES}
            print(json.dumps([c, s, v]), file=out)

    def costs(key):
        c, m = key
        result = {}
        for r in ROLES:
            req, size, n = invoke(root, r, "count", c, m, 4)
            trace = root / f"{c}-{m}-{r}.cg"
            invoke(root, r, "time", c, m, 8, "valgrind", "--tool=callgrind",
                   "--quiet", "--collect-atstart=no", "--toggle-collect=*record_window",
                   "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                   f"--callgrind-out-file={trace}")
            ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
            result[r] = [req, size, n, ir]
        return c, m, result

    with (root / "costs.jsonl").open("x") as out, ThreadPoolExecutor(2) as pool:
        for row in pool.map(costs, CELLS):
            print(json.dumps(row), file=out, flush=True)


def schedule():
    for block, case, mode, peers in order():
        yield block, case, mode, ROLES if peers[0] == "pbrs" else ROLES[::-1]


def pair(root):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to one CPU")
    with (root / "times.jsonl").open("x") as out:
        for block, c, m, roles in schedule():
            result = {r: invoke(root, r, "time", c, m, samples(c)) for r in roles}
            print(json.dumps([block, c, m, result]), file=out, flush=True)


def replay(root):
    print("case source bytes  old:live read first  new:live read first")
    for c, s, v in rows(root, "live.jsonl", product(SHAPES, SOURCES, [ROLES])):
        old, new = v.values()
        if (len(new) != 4 or old[0] != new[0] or old[-1] != new[-1]
                or not min(new[:3]) or any(y > x for x, y in zip(old, new, strict=True))):
            raise ValueError((c, s, v))
        print(c, s, *old, *new[1:])

    pairs = {}
    for _, c, m, v in rows(root, "times.jsonl", schedule()):
        pair = []
        for role in ROLES:
            cpu, p50, p99, batch, n = v[role]
            if batch != 1 or n != samples(c) or not cpu or not 0 < p50 <= p99:
                raise ValueError(v)
            pair.append((cpu / n, p50, p99))
        pairs.setdefault((c, m), []).append(pair)

    print("case mode  requests  old:B Ir CPU p50 p99  new:B Ir CPU p50 p99  new wins:CPU p50 p99")
    changes = []
    for c, m, v in rows(root, "costs.jsonl", ((c, m, ROLES) for c, m in CELLS)):
        old, new = v.values()
        if old[0] != new[0] or old[1] < new[1]:
            raise ValueError((c, m, v))
        print(c, m, old[0] // 4, end="  ")
        for i, (calls, size, n, ir) in enumerate(v.values()):
            if n != 4 or calls % n or size % n or not ir:
                raise ValueError(v)
            stats = [median(t[i][j] for t in pairs[c, m]) for j in range(3)]
            print(size // n, f"{ir/8:.2f}", *(f"{x:.2f}" for x in stats), end="  ")
        print(*(sum(b[j] < a[j] for a, b in pairs[c, m]) for j in range(3)))
        changes.append((new[3]/old[3]-1, c, m))
    worst, c, m = max(changes)
    print("largest instruction change", c, m, f"{worst:+.2%}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", nargs="?", choices=("profile", "pair", "replay"), default="replay")
    parser.add_argument("folder", nargs="?", type=Path, default=Path(__file__).parent)
    args = parser.parse_args()
    {"profile": profile, "pair": pair, "replay": replay}[args.action](args.folder)
