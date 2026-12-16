"""Replay or collect controls where the consumer, edited field or output sink changes."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

ARMS = ("base", "candidate")
EDITED = [(op, str(width)) for op in ("scalar", "owned", "buffer", "setbuffer", "batch")
          for width in (1, 2, 3, 8, 10)]
EDITED += [(op, str(width)) for op in ("name", "map") for width in (3, 80)]
UNKNOWN = [(op, shape) for op in ("size", "owned", "reused") for shape in ("none", "one", "many", "groups")]
CASES = {"edited": EDITED, "unknown": UNKNOWN}


def hashes():
    return {name: hashlib.sha256(Path(name).read_bytes()).hexdigest()
            for kind in CASES for name in [kind + ".rs", *[arm + "." + kind for arm in ARMS]]}


def count(arm, kind, op, shape, n):
    profile = Path("counts.cg")
    command = ["valgrind", "--quiet", "--tool=callgrind", "--callgrind-out-file=" + str(profile),
               f"./{arm}.{kind}"]
    if kind == "edited":
        command.append("pbrs")
    subprocess.run([*command, op, shape, str(n)], check=True, stdout=subprocess.DEVNULL)
    return int(re.search(r"^totals: (\d+)$", profile.read_text(), re.M)[1])


def capture():
    pins = hashes()
    rows = []
    for kind, cases in CASES.items():
        for op, shape in cases:
            pairs = {arm: [count(arm, kind, op, shape, n) for n in (1024, 2048)] for arm in ARMS}
            rows.append([kind, op, shape, pairs])
            print(kind, op, shape, pairs, flush=True)
    if hashes() != pins:
        raise ValueError("inputs changed")
    return dict(pins=pins, rows=rows)


def report(data):
    pins = data["pins"]
    names = {k + "." + kind for kind in CASES for k in ARMS} | {kind + ".rs" for kind in CASES}
    if set(pins) != names or not all(re.fullmatch("[a-f0-9]{64}", h) for h in pins.values()):
        raise ValueError("wrong control inputs")
    keys = [(kind, *case) for kind, cases in CASES.items() for case in cases]
    for key, row in zip(keys, data["rows"], strict=True):
        if key != tuple(row[:3]) or tuple(row[3]) != ARMS:
            raise ValueError("unexpected control")
        counts = []
        for low, high in row[3].values():
            if not 0 < low < high:
                raise ValueError("non-increasing counts")
            counts.append((high - low) / 1024)
        delta = counts[1] / counts[0] - 1
        print(*key, *(f"{v:.2f}" for v in counts), f"{delta:+.2%}" + (" review" if delta > 0.01 else ""))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("file", type=Path)
    cli.add_argument("--capture", action="store_true")
    args = cli.parse_args()
    if args.capture:
        with args.file.open("x") as f:
            json.dump(capture(), f, separators=(",", ":"))
            f.write("\n")
    report(json.loads(args.file.read_text()))
