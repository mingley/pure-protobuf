"""Canonical wire controls for Google's generated Batch message."""
from pathlib import Path
import sys

WIDTHS = {2: 4, 3: 8, 4: 4, 5: 8, 6: 1, 16: 4, 2048: 8}
VALUES = {
    1: [0, 1],
    4: [0, 1, 0x80000000, 0x7f800000, 0xff800000, 0x7fc0abcd, 0x7fa12345, 0xffffffff],
    8: [0, 1, 1 << 63, 0x7ff0000000000000, 0xfff0000000000000, 0x7ff8abcdef012345,
        0x7ff0000000123456, 0xffffffffffffffff],
}


def varint(n):
    return bytes([n]) if n < 128 else bytes([128 | (n & 127)]) + varint(n >> 7)


def frame(f, payload):
    return varint(f * 8 + 2) + varint(len(payload)) + payload if payload else b""


def packed(f, n):
    width = WIDTHS[f]
    cycle = b"".join(v.to_bytes(width, "little") for v in VALUES[width])
    return frame(f, (cycle * (n // len(VALUES[width]) + 1))[:n*width])


def fixtures():
    yield "empty", b""
    yield "scalar", b"\x08\x07"
    yield "varint", frame(7, bytes([1, 2, 128, 1]) * 40)
    yield "negative-first", frame(7, varint(2**64 - 1) + bytes([1]) * 10)
    yield "long-pair", frame(7, varint(2**63 - 1) + varint(2**64 - 1))
    yield "small-long-pair", frame(7, bytes([1]) + varint(2**63 - 1) + varint(2**64 - 1))
    yield "blob", frame(2049, bytes(1024))
    yield "suffix", packed(2, 2) + frame(2049, bytes(12))
    yield "suffix-wide", packed(2048, 1) + frame(2049, bytes(60))
    for f, width in WIDTHS.items():
        for n in sorted({1, 2, 8, 127 // width, 128 // width, 256, 16383 // width, 16384 // width}):
            yield f"f{f}-{n}", packed(f, n)
    for n in (1, 2, 8, 16, 31, 32, 256):
        yield f"mixed-{n}", (b"\x08\x07" + b"".join(packed(f, n) for f in range(2, 7))
                             + frame(7, bytes([1, 2, 128, 1])) + packed(16, n)
                             + packed(2048, n) + frame(2049, b"tail"))


if __name__ == "__main__":
    dest = Path(sys.argv[1])
    dest.mkdir()
    for name, wire in fixtures():
        (dest / name).write_bytes(wire)
