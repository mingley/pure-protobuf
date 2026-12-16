"""Check clone requests after another generation. Run from the repository root."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from spread import fixtures, heap_rows, wire

HERE = Path(__file__).resolve().parent
KEYS = [(width, offset) for width in (1, 2, 3, 5, 7, 8, 9, 11, 16, 32)
        for offset in range(width)]


def capture(arms):
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "input"
        for name, tag, labels in fixtures():
            data = wire(tag, labels)
            src.write_bytes(data)
            row = dict(name=name, wire=sha256(data).hexdigest())
            for key, folder in zip(("base", "fast"), arms, strict=True):
                exe = Path(folder) / "target/release/kernel-packed"
                lines = subprocess.check_output([exe, src], text=True).splitlines()
                if len(lines) != 3:
                    raise ValueError("expected parse, copy and second copy")
                row[key] = heap_rows("\n".join(lines[1:]), 14)
            print(json.dumps(row, separators=(",", ":")))


def offsets(path):
    for key, line in zip(KEYS, path.read_text().splitlines(), strict=True):
        words = line.split()
        if key != tuple(map(int, words[:2])) or len(words) != 16:
            raise ValueError(f"bad offset {key}")
        yield heap_rows(" ".join(words[2:9])+"\n"+" ".join(words[9:]), 14)


def compare(label, pairs):
    better = [0, 0]
    for key, base, fast in pairs:
        for i, (left, right) in enumerate(zip(base, fast, strict=True)):
            if any(a > b for a, b in zip(right, left, strict=True)):
                raise ValueError(f"{key} grew at copy {i+1}")
            better[i] += int(left[0] > right[0])
        if fast[1][0] > fast[0][0]:
            raise ValueError(f"{key} extra requests in second copy")
    print(label, "lower request counts by generation", *better)


def rows(name):
    return map(json.loads, (HERE/name).read_text().splitlines())


def dictionaries():
    for (name, tag, values), sample, copies in zip(
            fixtures(), rows("spread.jsonl"), rows("copies.jsonl"), strict=True):
        for row in (sample, copies):
            if row["name"] != name or row["wire"] != sha256(wire(tag, values)).hexdigest():
                raise ValueError(f"wrong wire for {name}")
            for role in ("base", "fast"):
                if not all(type(v) is int for arm in row[role] for v in arm):
                    raise ValueError(f"invalid count at {name}")
                heap_rows("\n".join(" ".join(map(str, arm)) for arm in row[role]), 14)
        for a, b in zip(sample["base"], sample["fast"], strict=True):
            if any(x < y for x, y in zip(a, b, strict=True)):
                raise ValueError(f"{name} grew")
        yield name, copies["base"], copies["fast"]


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--capture":
        capture(sys.argv[2:])
    elif len(sys.argv) == 1:
        compare("offsets", zip(KEYS, offsets(HERE.parent/"kernel-payload-lifetime/final.txt"),
                               offsets(HERE/"reclone.txt"), strict=True))
        compare("dictionaries", dictionaries())
    else:
        sys.exit("usage: check.py [--capture PRIOR NEW]")
