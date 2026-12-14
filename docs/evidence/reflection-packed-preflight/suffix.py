"""Run the ten PK-18k/l suffix controls on fresh, reused and size operations."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

root = Path.cwd()
sys.path.insert(0, str(root))
from timing import SIDES

cases = {}
for count in (3, 128):
    ids = ",".join(["0"] * count)
    words = ",".join(["1"] * 256)
    for n in (0, 8, 65):
        cases[f"ids-{count}-suffix-{n}"] = f'ids: [{ids}] words: [{words}] label: "{"x" * n}"'
ids, words = ",".join(["0"] * 126), ",".join(["1"] * 64)
for n in (8, 10):
    doubles = ",".join(["1.5"] * n)
    cases[f"uneven-{n}"] = f"ids: [{ids}] words: [{words}] readings: [{doubles}]"
cases["word"] = 'ids: [0, -1, 2] words: 1 flags: [true, false] label: "ok"'
cases["ids"] = "ids: 1 words: [0, 1] code: 2"
slots = ("empty", "one", "short", "ids", "mixed", "wide", "words", "double", "sint", "bool")

with tempfile.TemporaryDirectory(dir=root) as scratch:
    work = Path(scratch)
    for source in [Path("profile.py"), Path("cases.fds"), *root.glob("*.bin")]:
        shutil.copy(source, work)
    for side in SIDES:
        if side != "peer":
            for ext in (".1", ".alloc"):
                name = side + ext
                os.link(name, work / name)
    for slot, text in zip(slots, cases.values(), strict=True):
        wire = subprocess.check_output(["protoc", "cases.proto", "--encode=study.Samples"],
                                       input=text.encode())
        (work / (slot + ".bin")).write_bytes(wire)
    subprocess.run([sys.executable, "-B", "profile.py", *SIDES], cwd=work, check=True)
    for side in SIDES:
        data = json.loads((work / f"{side}.json").read_text())
        mapped = {name + op: data[slot + op] for name, slot in zip(cases, slots, strict=True)
                  for op in ("/fresh", "/reuse", "/length")}
        Path(f"{side}-suffix.json").write_text(json.dumps(mapped) + "\n")
