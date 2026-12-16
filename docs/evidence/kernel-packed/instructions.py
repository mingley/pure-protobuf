"""Check generated public APIs, heap traffic and Callgrind instructions in record_window."""
from pathlib import Path
import json
import re
import subprocess
import sys
import frames

PROFILE = ("f2-1 f2-8 f2-256 f3-256 f4-32 f5-16 f6-1 f6-256 f16-8 f2048-8 "
           "empty scalar blob suffix suffix-wide varint negative-first long-pair small-long-pair mixed-1 mixed-256").split()


def run(*args):
    return subprocess.check_output(args, text=True)


def collect(root, role):
    directory = root / role
    for src in sorted((root / "data").iterdir()):
        for tool in ("time", "count"):
            run(directory / tool, src, "check")
        for op in ("write", "size"):
            reqs, b, frees = map(int, run(directory / "count", src, op, "4").split())
            row = dict(case=src.name, op=op, requests=reqs/4, bytes=b/4, frees=frees/4)
            if src.name in PROFILE:
                p = directory / f"{src.name}-{op}.cg"
                run("valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                    "--toggle-collect=*record_window*", "--compress-pos=no",
                    "--compress-strings=no", "--separate-callers=32",
                    f"--callgrind-out-file={p}", directory / "time", src, op, "8", "profile")
                row["instructions"] = int(re.search(r"^summary: (\d+)", p.read_text(), re.M)[1]) / 8
                assert row["instructions"] > 0
                frames.draw(p)
            print(json.dumps(row), flush=True)


if __name__ == "__main__":
    collect(Path(sys.argv[1]), sys.argv[2])
