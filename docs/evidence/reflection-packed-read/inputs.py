"""Add alternate wire layouts to the existing study.Samples writer fixtures."""
from pathlib import Path
from subprocess import run

# Split precisely between the one- and two-byte varints of the 0..255 input.
first = bytes(range(128))
rest = b"".join(bytes((v, 1)) for v in range(128, 256))
packed = b"\x0a\x80\x01" + first
expanded = b"".join(bytes((8, v, 1)) for v in range(128, 256))
original = Path("ids.bin").read_bytes()
assert original == b"\x0a\x80\x03" + first + rest
alternate = {
    "split": packed + b"\x0a\0\x0a\x80\x02" + rest,
    "hybrid": packed + b"\x0a\0" + expanded,
    "unpacked": b"".join(bytes((8, v)) for v in first) + expanded,
}
for key, wire in alternate.items():
    Path(f"{key}.bin").write_bytes(wire)

# A valid next field cannot supply the last byte of a short packed value.
bad = {
    "varint": b"\x0a\x02\x01\x80\x38\x2a",
    "fixed": b"\x12\x07" + bytes(range(7)) + b"\x38\x2a",
    "truncated": original[:-1],
}


def protoc(arg, wire, *, valid=True):
    result = run(["protoc", "cases.proto", f"--{arg}=study.Samples"],
                 input=wire, capture_output=True)
    if valid:
        result.check_returncode()
    else:
        assert result.returncode != 0 and b"Failed to parse input" in result.stderr
    return result.stdout


for path in sorted(Path(".").glob("*.bin")):
    wire = path.read_bytes()
    canonical = protoc("encode", protoc("decode", wire))
    assert canonical == (original if path.stem in alternate else wire), path
    path.with_suffix(".expected").write_bytes(canonical)
for key, wire in bad.items():
    protoc("decode", wire, valid=False)
    Path(f"{key}.bad").write_bytes(wire)
