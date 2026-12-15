"""Measure generated children with both layouts, or replay the captured reports."""
import argparse
from itertools import product
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-count-storage").resolve()))
import measure as m
import repeat

CASES = ("nested", "nested-none", "nested-empty", "nested-sparse",
         "large", "large-none", "large-empty", "large-sparse", "large-leaf", "large-bare")
OPS = ("drop", "read", "cached", "keep", "forward", "edit")
m.LIVE = list(product(CASES, m.SOURCES))
m.CELLS = [(c, f"{s}-{op}") for c, s in m.LIVE for op in OPS]
m.samples = lambda c: 4001 if c.startswith("nested") else 1001 if c == "large" else 201

# Include the original messages and two sparse controls. Compare a second
# process running the identical base executable alongside the trial.
repeat.FIXTURES = tuple(c for c in CASES if c.startswith("large"))
repeat.KEYS = [
    (c, mode) for c in ("nested", "large")
    for mode in ("slice-drop", "slice-read", "shared-read")
] + [("nested-none", "slice-drop"), ("large-sparse", "slice-read")]


def capture(root, role):
    m.profile(root, role)
    if role == "prost":
        return
    for case in ("nested", "large"):
        trace = root / f"{case}-{role}.cg"
        m.invoke(root, role, "time", case, "slice-read", 8, "valgrind",
                 "--tool=callgrind", "--quiet", "--collect-atstart=no",
                 "--toggle-collect=*record_window", "--compress-pos=no",
                 "--compress-strings=no", "--separate-callers=32",
                 f"--callgrind-out-file={trace}")
        total = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
        rows = [json.loads(line) for line in (root / f"{role}.jsonl").read_text().splitlines()]
        assert total == next(row[-1] for row in rows if row[:2] == [case, "slice-read"])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("action", choices=("profile", "pair", "repeat", "replay"),
                     nargs="?", default="replay")
    cli.add_argument("root", type=Path, nargs="?", default=Path(__file__).parent)
    cli.add_argument("--role", choices=m.ROLES)
    args = cli.parse_args()
    if args.action == "profile":
        if not args.role:
            cli.error("profile needs --role")
        capture(args.root, args.role)
    elif args.action == "replay":
        m.replay(args.root)
        repeat.replay(args.root)
    else:
        (repeat.run if args.action == "repeat" else m.pair)(args.root)


if __name__ == "__main__":
    main()
