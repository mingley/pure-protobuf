"""Profile additional packed bool lengths through the unchanged full consumer."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

lengths = (1, 2, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 63, 64, 65, 127, 128, 129)
slots = [case.split("/")[0] for case in json.loads(Path("current.json").read_bytes())
         if case.endswith("/fresh") and not case.startswith("depth-")][:len(lengths)]
sides = sys.argv[1:] or ["current", "checked", "peer"]
with TemporaryDirectory(dir=".") as scratch:
    work = Path(scratch)
    for source in [Path("profile.py"), Path("cases.fds"), *Path.cwd().glob("*.bin")]:
        shutil.copy(source, work)
    for side in {"current", *sides} - {"peer"}:
        for suffix in (".1", ".alloc"):
            binary = side + suffix
            os.link(binary, work / binary)
    for slot, count in zip(slots, lengths, strict=True):
        flags = ("true", "false") * count
        text = "flags: [" + ",".join(flags[:count]) + "]"
        wire = subprocess.check_output(["protoc", "cases.proto", "--encode=study.Samples"],
                                       input=text.encode())
        (work / (slot + ".bin")).write_bytes(wire)
    subprocess.run([sys.executable, "-B", "profile.py", *sides], cwd=work, check=True)
    for side in sides:
        data = json.loads((work / f"{side}.json").read_bytes())
        records = {f"bool-{n}/{op}": data[f"{slot}/{op}"]
                   for slot, n in zip(slots, lengths, strict=True)
                   for op in ("fresh", "reuse", "length")}
        Path(f"{side}-flags.json").write_text(json.dumps(records) + "\n")
