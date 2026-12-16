"""Check heap traffic and canonical output across two packed wire runs."""
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, "docs/evidence/kernel-packed")
from cases import WIDTHS, frame

out = Path(sys.argv[1])


def meter(arm):
    return subprocess.check_output(
        [out / arm / "split", out / "split", "read", "4", out / "full"], text=True
    ).strip()


for field, width in WIDTHS.items():
    element = bytes([1]) * width
    for n in (3, 5, 7, 11, 15, 31, 63, 127, 255):
        for m in (1, 4, n):
            (out / "split").write_bytes(frame(field, element * n) + frame(field, element * m))
            (out / "full").write_bytes(frame(field, element * (n + m)))
            print(field, n, m, meter("base"), meter("fast"))
