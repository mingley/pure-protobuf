"""Exercise the generated packed_uint64_pairs fixtures with protoc and Python upb."""
from pathlib import Path
from subprocess import check_output, run
from tempfile import TemporaryDirectory
import sys

from google import protobuf
from google.protobuf.internal import api_implementation

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

repo = Path(__file__).resolve().parents[3]
schema = repo / "tests/frontend_corpus/proto/protobuf"
proto = ["protoc", "-I", str(schema), "google/protobuf/test_messages_proto3.proto"]
message = "protobuf_test_messages.proto3.TestAllTypesProto3"


def value(start, width):
    return sum((1 if i == 9 else start + i) << (7 * i) for i in range(width))


def groups(start, width):
    return bytes(128 + start + i for i in range(width - 1)) + bytes([
        1 if width == 10 else start + width - 1
    ])


def encode(values, a, start, width):
    text = "".join(f"packed_uint64: {v}\n" for v in values).encode()
    wire = check_output([*proto, f"--encode={message}"], input=text)
    fields = groups(1, a) + groups(start, width) + b"\x7f" * 10
    if wire != bytes([0xf2, 4, len(fields)]) + fields:
        raise ValueError("wire differs from the Rust test fixture")
    if check_output([*proto, f"--decode={message}"], input=wire) != text:
        raise ValueError("protoc round trip")
    return wire


with TemporaryDirectory() as output:
    check_output([*proto, f"--python_out={output}"])
    sys.path.insert(0, str(Path(output) / "google/protobuf"))
    from test_messages_proto3_pb2 import TestAllTypesProto3
    from google.protobuf.message import DecodeError

    for a in range(5, 10):
        for b in range(1, 11):
            values = [value(1, a), value(33, b)] + [127] * 10
            wire = encode(values, a, 33, b)
            parsed = TestAllTypesProto3.FromString(wire)
            if list(parsed.packed_uint64) != values or parsed.SerializeToString() != wire:
                raise ValueError(("upb read", a, b))
            replacement = 1 if b == 10 else 10
            values[1] = value(49, replacement)
            parsed.packed_uint64[1] = values[1]
            if parsed.SerializeToString() != encode(values, a, 49, replacement):
                raise ValueError(("upb edit", a, b))
            if b > 1:
                cut = bytes([0xf2, 4, a + b - 1]) + wire[3:3 + a + b - 1] + b"\x08\x01"
                result = run([*proto, f"--decode={message}"], input=cut, capture_output=True)
                if result.returncode != 1 or b"Failed to parse input" not in result.stderr:
                    raise ValueError(("protoc truncation", a, b, result))
                try:
                    TestAllTypesProto3.FromString(cut)
                except DecodeError:
                    continue
                raise ValueError(("upb truncation", a, b))
print("protoc and upb passed 50 pairs, 50 edits and 45 field-boundary rejections")
