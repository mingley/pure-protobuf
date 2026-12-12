"""Check the packed_uint64_tenth_byte fixture with C++ protoc and Python upb."""
from pathlib import Path
from subprocess import check_output, run
from tempfile import TemporaryDirectory
import sys

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

repo = Path(__file__).resolve().parents[3]
if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")
schema = repo / "tests/frontend_corpus/proto/protobuf"
proto = ["protoc", "-I", str(schema), "google/protobuf/test_messages_proto3.proto"]
message = "protobuf_test_messages.proto3.TestAllTypesProto3"

with TemporaryDirectory() as output:
    check_output([*proto, f"--python_out={output}"])
    sys.path.insert(0, str(Path(output) / "google/protobuf"))
    from test_messages_proto3_pb2 import TestAllTypesProto3

    prefix = bytes.fromhex("81 82 83 84 85 86 87 88 c9")
    wire = b"\xf2\x04\x1a" + prefix + b"\0" + prefix + b"\x01" + bytes(range(1, 7))
    low = 0x49101C305080C101
    values = [low, low | (1 << 63), 1, 2, 3, 4, 5, 6]
    canonical = b"\xf2\x04\x19" + prefix[:8] + b"\x49" + wire[13:]
    text = check_output([*proto, f"--decode={message}"], input=wire)
    if text.splitlines() != [f"packed_uint64: {v}".encode() for v in values]:
        raise ValueError("protoc values")
    if check_output([*proto, f"--encode={message}"], input=text) != canonical:
        raise ValueError("protoc encoding")
    msg = TestAllTypesProto3.FromString(wire)
    if list(msg.packed_uint64) != values or msg.SerializeToString() != canonical:
        raise ValueError("upb values or encoding")
    print("Both peers preserved bit 63 and removed the redundant tenth byte.")

    for index, offset in enumerate((12, 22)):
        invalid = bytearray(wire)
        invalid[offset] = 2
        truncated = values.copy()
        truncated[index] = low
        text = check_output([*proto, f"--decode={message}"], input=invalid)
        if text.splitlines() != [f"packed_uint64: {v}".encode() for v in truncated]:
            raise ValueError("protoc overflow behavior changed")
        if list(TestAllTypesProto3.FromString(invalid).packed_uint64) != truncated:
            raise ValueError("upb overflow behavior changed")

        invalid[offset] = 0x80
        cut = bytearray(wire[:offset])
        cut[2] = len(cut) - 3
        for bad in (invalid, cut):
            result = run([*proto, f"--decode={message}"], input=bad, capture_output=True)
            if result.returncode == 0 or b"Failed to parse input" not in result.stderr:
                raise ValueError("protoc accepted an unfinished value")
            try:
                TestAllTypesProto3.FromString(bad)
            except DecodeError:
                pass
            else:
                raise ValueError("upb accepted an unfinished value")
    print("Both dropped excess bits for 0x02 and rejected 0x80 and a missing tenth byte.")

    deltas = [-2, -1, 0, 1, 2]
    for field, size in [("packed_int64", 26), ("packed_sint64", 8)]:
        message_bytes = TestAllTypesProto3(**{field: deltas}).SerializeToString()
        source = "".join(f"{field}: {x}\n" for x in deltas).encode()
        if (len(message_bytes) != size or
                check_output([*proto, f"--encode={message}"], input=source) != message_bytes):
            raise ValueError(f"{field} size or encoding")
        print(f"{field} uses {size} bytes, including its key and length.")
