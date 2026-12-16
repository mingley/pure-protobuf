"""Compare narrow integers with wide values at different positions."""
import subprocess
from pathlib import Path
import sys

sys.path[:0] = ["docs/evidence/kernel-packed-decode", "docs/evidence/kernel-packed"]
from cases import frame, varint
import timing


def fixtures():
    wide = varint((1 << 64) - 1)
    for n in (1, 4, 5, 8, 16, 64, 256):
        yield f"narrow-{n}", bytes(i & 127 for i in range(n))
    for n in (1, 5, 16, 256):
        for i in sorted({0, n // 2, n - 1}):
            yield f"wide-{n}-{i}", bytes([1]) * i + wide + bytes([1]) * (n - i - 1)
    yield "two-byte", varint(300) * 128
    yield "ten-byte", wide * 32
    yield "alternating", (b"\x01" + varint(300)) * 64


def prepare(root):
    for name, body in fixtures():
        dest = root / "data" / name
        dest.write_bytes(frame(7, body))
        subprocess.run([root / "peer", root / "desc", dest], check=True)


def sizes(reference):
    counts = {name: 128 if len(body) >= 64 else 256 for name, body in fixtures()}
    counts.update({k: reference[k] for k in ("varint", "negative-first", "long-pair", "small-long-pair")})
    return counts


if __name__ == "__main__":
    timing.SIZES = sizes(timing.SIZES)
    if len(sys.argv) == 3 and sys.argv[1] == "prepare":
        prepare(Path(sys.argv[2]))
    elif len(sys.argv) == 3 and sys.argv[1] == "measure":
        timing.measure(Path(sys.argv[2]))
    else:
        timing.report(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent / "widths")
