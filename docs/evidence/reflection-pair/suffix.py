"""Probe two short pairs followed by a scalar that used to fit."""
from pathlib import Path
import json
import shutil
from subprocess import check_output
import tempfile

cases = {
    "word": ('ids: [0, -1, 2] words: 1 flags: [true, false] label: "ok"', 28),
    "ids": ("ids: 1 words: [0, 1] code: 2", 15),
}
records = {}
with tempfile.TemporaryDirectory(dir=".") as scratch:
    folder = Path(scratch)
    shutil.copy("cases.fds", folder)
    for file in Path.cwd().glob("*.bin"):
        shutil.copy(file, folder / file.name)
    for key, (text, size) in cases.items():
        wire = check_output(["protoc", "cases.proto", "--encode=study.Samples"], input=text.encode())
        assert len(wire) == size
        (folder / "empty.bin").write_bytes(wire)
        for side in ("current", "pair", "direct", "peer"):
            filename = ("current" if side == "peer" else side) + ".alloc"
            mode = "peer" if side == "peer" else "native"
            rows = check_output([Path.cwd() / filename, mode, "alloc"], cwd=folder, text=True)
            fresh = [row.split() for row in rows.splitlines() if row.startswith("empty/fresh ")]
            (name, length, calls, requested), = fresh
            assert int(length) == size
            records.setdefault(key, {})[side] = [size, int(calls), int(requested)]
Path("suffix.json").write_text(json.dumps(records, indent=2) + "\n")
