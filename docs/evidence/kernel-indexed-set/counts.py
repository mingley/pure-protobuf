"""Heap and Callgrind controls for indexed writes and adjacent operations."""
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys

SIZES = (1, 8, 256, 2048)
EDITS = [(n, op) for n in SIZES for op in
         (("0",) if n == 1 else ("0", str(n // 2), str(n - 1), "cycle"))]
CONTROLS = [(n, op) for n in (1, 8, 256) for op in ("read", "push", "parse", "write")]


def operations(n, op):
    if (n, op) in CONTROLS:
        return 16
    return max(n, 1024) if op == "cycle" else 1024


def sha(path):
    return sha256(path.read_bytes()).hexdigest()


def collect(root, arm):
    dst = root / arm
    rows = []
    for n, op in EDITS + CONTROLS:
        src = root / f"data/f3-{n}"
        count = operations(n, op)
        fields = [src, str(count), op]
        heap = subprocess.check_output([dst / "count", *fields], text=True)
        cg = dst / "edit.cg" if (n, op) == (256, "0") else dst / "other.cg"
        subprocess.run(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                        "--toggle-collect=*record_window*", "--compress-pos=no", "--compress-strings=no",
                        "--separate-callers=32", f"--callgrind-out-file={cg}",
                        dst / "time", *fields], check=True, stdout=subprocess.DEVNULL)
        profile = cg.read_text()
        total = int(re.search(r"^summary: (\d+)$", profile, re.M)[1])
        if not total or f"totals: {total}\n" not in profile or "record_window" not in profile:
            raise ValueError("profile")
        rows.append([n, op, count, total, list(map(int, heap.split()))])
        print(n, op, total / count, heap.strip(), flush=True)
    with (dst / "counts.json").open("x") as out:
        json.dump(dict(time=sha(dst / "time"), count=sha(dst / "count"), rows=rows), out)
        out.write("\n")


if __name__ == "__main__":
    collect(Path(sys.argv[1]).resolve(), sys.argv[2])
