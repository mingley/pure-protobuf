"""Check equivalent results on independent inputs and profile the Rust edit loops."""
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
import re
import struct
import subprocess
import sys

ARMS = ("base", "new", "c")
SHAPES = ("fixed", "cycle")
CELLS = list(product(SHAPES, ("fresh", "held")))
COUNT = 16384
N = 1 << 20


def hashes(root):
    names = [f"{arm}-{shape}" for arm, shape in product(ARMS, SHAPES)]
    return {name: sha256((root / name).read_bytes()).hexdigest() for name in names}


def command(root, arm, shape, view, n):
    desc = [root / "desc"] if arm == "c" else []
    return [root / f"{arm}-{shape}", *desc, root / "data/f3-256", view, str(n)]


def check_outputs(root):
    before = (root / "data/f3-256").read_bytes()
    assert len(before) == 2051 and before[:3] == bytes.fromhex("1a8010")
    for shape, view in CELLS:
        for n in (256, COUNT, N):
            values = list(struct.unpack("<256Q", before[3:]))
            if shape == "cycle":
                values[:] = range(n - 256, n)
            else:
                values[0] = n - 1
            expected = before[:3] + struct.pack("<256Q", *values)
            for arm in ARMS:
                dest = root / f"{arm}.wire"
                dest.unlink(missing_ok=True)
                subprocess.check_output([*command(root, arm, shape, view, n), dest])
                if dest.read_bytes() != expected:
                    raise ValueError((shape, view, n, arm))


def capture(root):
    data = dict(hashes=hashes(root), rows=[])
    check_outputs(root)
    for shape, view in CELLS:
        for arm in ARMS[:2]:
            name = root / f"{arm}-{shape}-{view}.cg"
            subprocess.run(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                            "--toggle-collect=*record_window*", "--compress-pos=no", "--compress-strings=no",
                            "--separate-callers=32", f"--callgrind-out-file={name}",
                            *command(root, arm, shape, view, COUNT)], check=True, stdout=subprocess.DEVNULL)
            text = name.read_text()
            total = int(re.search(r"^totals: (\d+)$", text, re.M)[1])
            if not total or f"summary: {total}\n" not in text or "edit_view::record_window" not in text:
                raise ValueError("instruction profile")
            print(shape, view, arm, total / COUNT)
            data["rows"].append([shape, view, arm, total])
    if data["hashes"] != hashes(root):
        raise ValueError("binary changed")
    with (root / "profile.json").open("x") as out:
        json.dump(data, out)
        out.write("\n")


if __name__ == "__main__":
    capture(Path(sys.argv[1]).resolve())
