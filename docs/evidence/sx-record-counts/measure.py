"""Collect operation costs and alternating pairs for the generated SX consumer."""
import json
import os
import re
import subprocess
import sys
from pathlib import Path

MODES = ("parse", "first", "second", "read", "forward", "edit", "numbers", "small")
DATA = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"


def run(*args):
    return subprocess.check_output(list(map(str, args)), text=True).strip()


def profile(folder, peer):
    result = {}
    for mode in MODES:
        calls, size, n = map(int, run(folder / "count", DATA, peer, mode, 4).split())
        assert calls % n == size % n == 0
        path = folder / f"{peer}-{mode}.cg"
        run("valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
            "--toggle-collect=*record_window", "--compress-pos=no", "--compress-strings=no",
            "--separate-callers=32", f"--callgrind-out-file={path}",
            folder / "time", DATA, peer, mode, 8)
        ir = int(re.search("^summary: (.*)$", path.read_text(), re.M)[1])
        assert ir > 0
        result[mode] = dict(calls=calls // n, bytes=size // n, ir=ir / (2*n))
        print(peer, mode, result[mode], flush=True)
    (folder / f"{peer}.json").write_text(json.dumps(result, indent=2) + "\n")


def one(folder, peer, mode, n):
    cpu, p50, p99, batch, repeats = map(
        int, run(folder / "time", DATA, peer, mode, n).split()
    )
    assert repeats == n and 0 < p50 <= p99 and cpu > 0
    return [cpu/(n*batch), p50/batch, p99/batch]


def pair(base, trial, output):
    # Three interleaved pairs of both orders, including a constant Prost control.
    jobs = [("base", base, "pbrs"), ("trial", trial, "pbrs"), ("prost", base, "prost")]
    with output.open("x") as out:
        for block in range(6):
            order = jobs[block//2:] + jobs[:block//2]
            if block % 2:
                order.reverse()
            for mode in MODES:
                n = 401 if mode in {"small", "numbers"} else 201
                times = {name: one(path, peer, mode, n) for name, path, peer in order}
                out.write(json.dumps(dict(block=block, mode=mode, times=times)) + "\n")
                out.flush()
            print("block", block, flush=True)


if __name__ == "__main__":
    action, *args = sys.argv[1:]
    if action == "profile":
        profile(Path(args[0]), args[1])
    elif action == "pair":
        pair(*map(Path, args))
    else:
        raise SystemExit("expected profile FOLDER LIBRARY or pair BASE TRIAL OUTPUT")
