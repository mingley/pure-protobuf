"""Record the x86-64 Ids sum loop in the proof harness with GNU binutils."""
import csv
from hashlib import sha256
from pathlib import Path
import subprocess
import sys

LOOP = bytes.fromhex("f30f6f14f0660fd4caf30f6f54f010660fd4c24883c6044939f075e4")


def locate(path):
    sections = subprocess.check_output(["objdump", "-h", path], text=True)
    [text] = [row.split() for row in sections.splitlines() if " .text " in row]
    delta = int(text[3], 16) - int(text[5], 16)
    symbols = subprocess.check_output(["nm", "-S", path], text=True)
    data = path.read_bytes()
    found = []
    for row in symbols.splitlines():
        if "pbrs_codec_proof3run" not in row or "3Ids" not in row:
            continue
        start, size = (int(s, 16) for s in row.split()[:2])
        code = data[start - delta:start - delta + size]
        if LOOP in code:
            assert code.count(LOOP) == 1
            found.append((start, code.index(LOOP)))
    [location] = found
    return location


def main(folder):
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(("binary", "function_hex", "offset_hex", "loop_hex", "mod_64", "loop_sha256"))
    for source in ("before-cpu", "view-cpu", "tail/view-cpu", "control-before",
                   "control-trial", "tail/control-trial", "layout/control-before",
                   "layout/control-trial"):
        start, offset = locate(folder / source)
        address = start + offset
        out.writerow((source, hex(start), hex(offset), hex(address), address % 64,
                      sha256(LOOP).hexdigest()))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
