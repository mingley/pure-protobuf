"""Validate generated Batch.ids (field 7) using the packed-decode probe directory.

Run from the repository root. The C read probe requires canonical input, so it
checks only expected bytes. The Rust split probes also check normalization.
The Rust integration tests check merge-prefix retention after parse errors.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, "docs/evidence/kernel-packed")
from cases import frame, packed, varint


def cases():
    # Each row carries a label, wire and expected canonical wire (None for errors).
    wide = varint((1 << 64) - 1)  # int64 -1
    narrow = bytes((0, 1, 63, 127, 2, 42, 126, 3)) * 33
    for n in (1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 15, 16, 17, 31, 32, 33, 127, 128, 129, 256):
        for label, prefix in (("short", b""), ("negative", wide)):
            wire = frame(7, prefix + narrow[:n])
            yield f"{label}-{n}", wire, wire
    for width in range(2, 11):
        word = varint(1 << (7 * (width - 1)))
        for i in (0, 1, 5, 9, 10):
            wire = frame(7, narrow[:i] + word + narrow[i:10])
            yield f"width-{width}-at-{i}", wire, wire

    widths = [varint(1 << (7 * n)) for n in range(10)]
    for label, words in (("ascending", widths), ("descending", widths[::-1])):
        wire = frame(7, b"".join(words))
        yield label, wire, wire

    mixed = wide + varint((1 << 63) - 1) + b"\x80\x01" + narrow[:11]
    left, right = packed(3, 3) + packed(6, 8), packed(16, 1)
    wire = left + frame(7, mixed) + right
    yield "siblings", wire, wire

    # frame() omits empty payloads. Emit an explicit empty run on input.
    empty = b"\x3a\x00"
    yield "empty", empty, b""
    for n in (0, 1, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 63, 127, 255):
        for m in (1, 4, 10):
            head, tail = narrow[:n], wide + narrow[:m]
            wire = (frame(7, head) or empty) + frame(7, tail)
            yield f"split-{n}-{m}", wire, frame(7, head + tail)
    wire = frame(7, b"\x01") + b"\x38" + wide + frame(7, mixed)
    yield "packed-unpacked", wire, frame(7, b"\x01" + wide + mixed)
    for i in (0, 1, 8, 10):
        for value in (0, 1, 127):
            for width in (2, 10):
                overlong = bytes([128 | value]) + b"\x80" * (width - 2) + b"\0"
                wire = frame(7, narrow[:i] + overlong + narrow[i:10])
                full = frame(7, narrow[:i] + bytes([value]) + narrow[i:10])
                yield f"nonminimal-{value}-width-{width}-at-{i}", wire, full

    for name, tail in (("truncated", b"\x80"), ("overflow", b"\x80" * 9 + b"\x02"),
                       ("unterminated", b"\xff" * 10)):
        for i, prefix in enumerate((b"", wide, narrow[:10], mixed)):
            yield f"{name}-{i}", frame(7, prefix + tail), None
    # A continuation cannot consume the next packed frame's tag or length.
    yield "cross-frame", frame(7, wide + b"\x80") + frame(7, b"\x01"), None


def verify(root):
    totals = Counter()
    with tempfile.TemporaryDirectory(dir=root) as scratch:
        src, full = Path(scratch) / "input", Path(scratch) / "expected"
        for name, wire, expected in cases():
            src.write_bytes(wire)
            if expected is None:
                for arm in ("base", "fast"):
                    result = subprocess.run([root / arm / "time", src, "check"], capture_output=True)
                    if result.returncode != 101 or b"on an `Err` value: ParseError" not in result.stderr:
                        raise SystemExit(f"{name}/{arm}: expected ParseError, got {result.returncode}, {result.stderr!r}")
                totals["rust_rejected"] += 1
                continue
            full.write_bytes(expected)
            try:
                subprocess.run([root / "peer", root / "desc", full], check=True)
                if wire == expected:
                    for arm in ("base", "fast"):
                        subprocess.run([root / arm / "time", src, "check"], check=True)
                    totals["canonical"] += 1
                else:
                    for arm in ("base", "fast"):
                        subprocess.run([root / arm / "split", src, "read", "4", full],
                                       check=True, stdout=subprocess.DEVNULL)
                    totals["normalized"] += 1
            except subprocess.CalledProcessError as error:
                raise SystemExit(f"{name}: {error}") from error
    return totals


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    args = parser.parse_args()
    print(json.dumps(verify(args.root.resolve()), sort_keys=True))
