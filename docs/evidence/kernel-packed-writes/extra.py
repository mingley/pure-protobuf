"""First field large enough to reserve before writing its header, then another field."""
from pathlib import Path
import sys

from cases import WIDTHS, frame, packed


def generate():
    for field, width in WIDTHS.items():
        for count in sorted({boundary // width + delta for boundary in (8, 16) for delta in (-1, 0, 1)}):
            for tail in (1, 13, 64, 256):
                yield f"f{field}-{count}-suffix-{tail}", packed(field, count) + frame(2049, bytes(tail))
    for count in (1, 2, 4, 8, 16, 32, 256):
        yield f"mixed-{count}-first", b"".join(packed(f, count) for f in WIDTHS) + frame(2049, b"tail")


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    directory.mkdir(exist_ok=True)
    for name, wire in generate():
        (directory / name).write_bytes(wire)
