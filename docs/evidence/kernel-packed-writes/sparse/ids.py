"""Packed int64 first, including wide and negative values, then optional bytes."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed")
from cases import frame, varint


def cases():
    for length in (1, 6, 7, 8, 9, 13, 14, 15, 16, 17, 127, 128, 129):
        for first in (1, 128, 2**64 - 1):
            prefix = varint(first)
            if len(prefix) > length:
                continue
            field = frame(7, prefix + bytes([1]) * (length - len(prefix)))
            for suffix in (0, 1, 13, 256):
                tail = frame(2049, bytes(suffix)) if suffix else b""
                yield f"ids-{len(prefix)}-{length}-{suffix}", field + tail


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    folder.mkdir()
    for name, wire in cases():
        (folder / name).write_bytes(wire)
