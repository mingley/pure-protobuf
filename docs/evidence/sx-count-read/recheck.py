"""Repeat every adverse timing signal with a second base as a noise control."""
from pathlib import Path

from reads import m
import repeat

# Keep both input modes and the four-to-five value boundary in the sample.
CORE = [
    ("sx", "slice-read"), ("sx", "shared-read"),
    ("sx", "slice-first"), ("sx", "shared-first"),
    ("mixed-4", "slice-first"), ("mixed-5", "slice-first"),
]


def keys(root):
    cells = list(CORE)
    for key, rows in m.timings(root).items():
        losses = [sum(r["trial"][j] > r["base"][j] for r in rows) for j in range(3)]
        if key not in cells and (losses[2] >= 5 or 6 in losses[:2]):
            cells.append(key)
    return cells


if __name__ == "__main__":
    import argparse

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("args", nargs="*")
    cli.add_argument("--boundary", action="store_true")
    options = cli.parse_args()
    run = options.args[:1] == ["run"]
    args = options.args[1:] if run else options.args
    if len(args) > 1 or (run and not args):
        cli.error("recheck.py [--boundary] [RESULTS] or recheck.py [--boundary] run RESULTS")
    root = Path(args[0]) if args else Path(__file__).parent
    repeat.KEYS = [
        ("mixed-4", "slice-first"), ("mixed-4", "shared-first"),
        ("small-4", "slice-first"), ("mixed-5", "slice-first"),
    ] if options.boundary else keys(root)
    if run:
        repeat.run(root)
    else:
        repeat.replay(root)
