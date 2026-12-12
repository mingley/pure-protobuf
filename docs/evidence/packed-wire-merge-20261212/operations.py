"""Record complete generated operations, subtracting process startup and preflight."""
import itertools
import json
from pathlib import Path
from subprocess import DEVNULL, check_output, run
import sys


CASES = list(itertools.product(("fixed", "int64"), ("parse", "write", "edit"),
                               (16, 256), (1, 2, 8)))
LARGE = list(itertools.product(("fixed",), ("parse", "size", "write", "edit"),
                               (4096, 1250000), (1, 2, 8)))


def args(label, case, updates, mode="cpu"):
    exe = "base" if label in ("control", "prost") else label
    peer = "prost" if label == "prost" else "pbrs"
    return [f"./{exe}.{mode}", peer, *map(str, case), str(updates)]


def capture(label):
    data = []
    for case in CASES + LARGE:
        raw = check_output(args(label, case, 1, "alloc"))
        memory = list(map(int, raw.split(b",")[2:]))
        costs = []
        if case in CASES:
            for loops in (8, 16):
                trace = case == ("fixed", "write", 256, 8) and loops == 16
                extra = ["--compress-pos=no", "--compress-strings=no", "--separate-callers=12"] if trace else []
                dest = Path(f"{label}.cg" if trace else "tmp.cg")
                run(["valgrind", "--quiet", "--tool=callgrind", "--callgrind-out-file=" + str(dest),
                     *extra, *args(label, case, loops)], check=True, stdout=DEVNULL)
                total, = (line for line in dest.read_text().splitlines() if line.startswith("summary:"))
                costs.append(int(total.split()[1]))
        data.append([*case, memory, costs])
    with Path(label + ".json").open("x") as f:
        json.dump(data, f)
        f.write("\n")


if __name__ == "__main__":
    capture(sys.argv[1])
