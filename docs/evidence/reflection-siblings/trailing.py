"""Hold the two packed fields fixed. Vary only the final scalar."""
import json
from pathlib import Path
import shutil
from subprocess import check_output
import tempfile

with tempfile.TemporaryDirectory(dir=".") as scratch:
    out = Path(scratch)
    shutil.copy("cases.fds", out)
    for f in Path.cwd().glob("*.bin"):
        shutil.copy(f, out / f.name)
    cases = {}
    for count in (3, 128):
        fields = "ids: [" + ",".join(["0"] * count) + "] words: [" + ",".join(["1"] * 256) + "]"
        for suffix in (0, 8, 65):
            tag = f"ids-{count}-suffix-{suffix}"
            text = fields + ' label: "' + "x" * suffix + '"'
            cases[tag] = check_output(["protoc", "cases.proto", "--encode=study.Samples"],
                                      input=text.encode())
    uneven = "ids: [" + ",".join(["0"] * 126) + "] words: [" + ",".join(["1"] * 64) + "]"
    for n in (8, 10):
        text = uneven + " readings: [" + ",".join(["1.5"] * n) + "]"
        cases[f"uneven-{n}"] = check_output(["protoc", "cases.proto", "--encode=study.Samples"],
                                            input=text.encode())
    slots = ("empty", "one", "short", "ids", "mixed", "wide", "words", "double")
    for key, wire in zip(slots, cases.values(), strict=True):
        (out / (key + ".bin")).write_bytes(wire)
    records = {}
    for side in ("current", "growth", "direct", "peer"):
        filename = ("current" if side == "peer" else side) + ".alloc"
        mode = "peer" if side == "peer" else "native"
        rows = check_output([Path.cwd() / filename, mode, "alloc"], cwd=out, text=True)
        fresh = {key: [int(size), int(calls), int(allocated)]
                 for key, size, calls, allocated in (line.split() for line in rows.splitlines())}
        for key, name in zip(slots, cases, strict=True):
            record = fresh[key + "/fresh"]
            assert record[0] == len(cases[name])
            records.setdefault(name, {})[side] = record
Path("trailing.json").write_text(json.dumps(records, indent=2) + "\n")
