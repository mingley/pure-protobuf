"""Rotate and reverse the PK-16c inputs between balanced process blocks."""
import argparse
from itertools import permutations
import os
from pathlib import Path
from runpy import run_path
from tempfile import TemporaryDirectory

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("study", type=Path)
parser.add_argument("cpu", type=int)
args = parser.parse_args()
folder = args.study.resolve()
capture = run_path(str(folder / "docs/evidence/reflection-json-names/capture.py"))
shared = capture["shared"]
cases = set("""skip-escaped-first sparse skip-bool-last skip-string-first skip-string-last
proto-0-asc one upper google-json FieldNameEscaped skip-null-last many empty json
nested raw-16-asc escaped-16-desc skip-object-last""".split())
rows = [line for line in (folder / "cases.txt").read_text().splitlines() if line.split()[0] in cases]
assert len(rows) == len(cases)
with TemporaryDirectory(dir=folder) as scratch:
    os.chdir(scratch)
    for f in ("grpc.fds", "legacy.fds"):
        Path(f).symlink_to(folder / f)
    arms = ["before", "after", "again"]
    binaries = [str(folder / arm / "clocked") for arm in arms[:2]]
    hashes = list(shared["hash_files"](binaries).values())
    taken = dict(cpu=str(args.cpu), binaries=hashes, start=shared["counters"](), blocks=[])
    taken["directions"] = []
    for step, order in enumerate(list(permutations(arms)) * 3):
        inputs = rows[step:] + rows[:step]
        Path("cases.txt").write_text("\n".join(inputs) + "\n")
        block = {}
        direction = "reverse" if step % 2 else "forward"
        taken["directions"].append(direction)
        expected = [x.split()[0] for x in (reversed(inputs) if step % 2 else inputs)]
        for role in order:
            cmd = binaries[int(role == "after")]
            # timed() supplies the mode. The next argument controls input order.
            block[role] = capture["timed"](str(args.cpu), cmd, direction)
            assert [k for k in block[role] if not k.startswith("parse.")] == expected
        taken["blocks"].append(block)
    taken["end"] = shared["counters"]()
    shared["save"](folder / "controls.json.gz", taken)
