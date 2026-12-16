"""Replay warmed packed payloads into preallocated user buffers."""
from pathlib import Path
import json
import re
import subprocess
import sys

cases = [(f"{action}-{src}", n) for src in ("slice", "shared")
         for action in ("original", "edited") for n in (15, 16, 17)]
cases += [("wide", n) for n in (1, 6, 7, 16)] + [("empty-zigzag", 0)]
roles = ("base", "held", "inline", "private")


def measure(folder, role):
    assert role in roles
    rows = []
    for mode, n in cases:
        path = folder / role / f"{mode}-{n}.cg"
        subprocess.run(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                        "--toggle-collect=*record_window", "--compress-pos=no",
                        "--compress-strings=no", "--separate-callers=16",
                        f"--callgrind-out-file={path}", folder / role / "probe", mode, str(n)],
                       check=True)
        text = path.read_text()
        ir = int(re.search(r"^summary: (\d+)$", text, re.M)[1])
        assert ir and f"totals: {ir}\n" in text and "events: Ir" in text
        calls = sum(map(int, re.findall(r"^cfn=[^\n']+::packed_bytes'[^\n]*\ncalls=(\d+)", text, re.M)))
        rows.append([mode, n, ir, calls])
    (folder / f"{role}.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))


def read(folder):
    rows = []
    for role in roles:
        data = list(map(json.loads, (folder / f"{role}.jsonl").read_text().splitlines()))
        for key, (mode, n, ir, calls) in zip(cases, data, strict=True):
            assert key == (mode, n) and type(ir) is int and ir > 0
            assert type(calls) is int and calls in (0, 1024)
        rows.append(data)
    print("case width", *roles, "getter calls per 1024")
    for key, batch in zip(cases, zip(*rows), strict=True):
        print(*key, *(round(row[2]/1024, 2) for row in batch), *(row[3] for row in batch))


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    if len(sys.argv) > 2:
        measure(folder, sys.argv[2])
    else:
        read(folder)
