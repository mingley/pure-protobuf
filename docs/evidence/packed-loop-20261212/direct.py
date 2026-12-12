"""Independent direct append controls. Compare N and 2N iterations to cancel startup."""
import itertools
import json
from pathlib import Path
import subprocess
import sys


CASES = list(itertools.product(("fixed", "varint"), ("slice", "wire"), (32, 4096), (1, 2, 8)))


def run(binary, case, updates):
    return [f"./{binary}", *map(str, case), str(updates)]


def profile(label):
    rows = []
    for case in CASES:
        costs = []
        for times in (8, 16):
            trace = case == ("varint", "slice", 32, 8)
            keep = trace and times == 16
            file = Path(f"{label}.cg" if keep else "sample.cg")
            options = ["--compress-pos=no", "--compress-strings=no", "--separate-callers=12"] if trace else []
            subprocess.run(["valgrind", "--quiet", "--tool=callgrind",
                            "--callgrind-out-file=" + str(file), *options,
                            *run(label + ".append.cpu", case, times)],
                           check=True, stdout=subprocess.DEVNULL)
            line, = (s for s in file.read_text().splitlines() if s.startswith("summary:"))
            costs.append(int(line.split()[1]))
        alloc = subprocess.check_output(run(label + ".append.alloc", case, 1))
        rows.append([*case, *costs, *map(int, alloc.split(b",")[2:])])
    with Path(label + ".json").open("x") as f:
        json.dump(rows, f)
        f.write("\n")


if __name__ == "__main__":
    profile(sys.argv[1])
