"""Measure a full consumer, a reordered repeat and PK-18p's minimal consumer."""
import gzip
import json
import os
from pathlib import Path
from subprocess import check_output, run
import sys
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "reflection-one-control"))
from sample import KEYS, orders

NATIVE = {"base": "current", "trial": "checked", "peer": "peer", "repeat": "current"}
PROGRAMS = ("original", "reordered", "minimal")
SWAPS = (("empty", "one"), ("short", "words-9"), ("ids", "double-9"),
         ("words", "double"), ("child-words", "control-2-2"))
NAMES = {k: v for a, b in SWAPS for k, v in ((a, b), (b, a))}


def key_for(key):
    name, op = key.split("/")
    return NAMES.get(name, name) + "/" + op


def reorder_inputs(root, directory):
    for src in [*root.glob("*.bin"), root / "cases.fds", root / "profile.py"]:
        dest = NAMES.get(src.stem, src.stem) + src.suffix
        os.link(src, directory / dest)
    for label in ("current", "checked"):
        for ext in (".0", ".1", ".alloc"):
            name = label + ext
            os.link(root / name, directory / name)


def profile(root, directory):
    labels = ("current", "checked", "peer")
    run([sys.executable, "-B", "profile.py", *labels], cwd=directory, check=True)
    for label in labels:
        raw = json.loads((directory / (label + ".json")).read_text())
        mapped = {key_for(key): row for key, row in raw.items()}
        assert len(mapped) == 156
        (root / (label + "-reordered.json")).write_text(json.dumps(mapped) + "\n")


def measure(client, side, d, directory):
    label, impl = ("current", "peer") if side == "peer" else (NATIVE[side], "native")
    binary = ("minimal-" if client == "minimal" else "") + label
    output = check_output([f"./{binary}.{d}", impl, "time"], cwd=directory, text=True)
    data = {}
    for line in output.splitlines():
        key, *items = line.split()
        if client == "reordered":
            key = key_for(key)
        assert key not in data
        data[key] = list(map(int, items))
    assert len(data) == (len(KEYS) if client == "minimal" else 156)
    return data


def timings(root, directory):
    assert len(os.sched_getaffinity(0)) == 1
    samples = {f"{client}.{d}": [] for client in PROGRAMS for d in (0, 1)}
    for i, order in enumerate(orders()):
        offset = i % len(PROGRAMS)
        for client in PROGRAMS[offset:] + PROGRAMS[:offset]:
            for d in (i % 2, 1 - i % 2):
                cwd = directory if client == "reordered" else root
                row = {side: measure(client, side, d, cwd) for side in order}
                samples[f"{client}.{d}"].append(row)
        print("round", i + 1, "of 12", flush=True)
    raw = json.dumps(samples, separators=(",", ":")).encode()
    (root / "samples.json.gz").write_bytes(gzip.compress(raw, mtime=0))


def screen(root):
    """Run the five minimal checks before investing in the full timing run."""
    assert len(os.sched_getaffinity(0)) == 1
    result = {}
    for d in (0, 1):
        runs = [{side: measure("minimal", side, d, root) for side in order}
                for order in orders()]
        result[f"minimal.{d}"] = runs
    (root / "screen.json.gz").write_bytes(gzip.compress(json.dumps(result).encode(), mtime=0))


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["profile"], ["screen"], ["time"]):
        sys.exit("usage: python3 -B measure.py profile|screen|time")
    root = Path.cwd()
    if sys.argv[1] == "screen":
        screen(root)
        sys.exit()
    with TemporaryDirectory(dir=root) as scratch:
        directory = Path(scratch)
        reorder_inputs(root, directory)
        (profile if sys.argv[1] == "profile" else timings)(root, directory)
