"""Check the two public packed_wide_int64_handoff fixtures against Google."""
from pathlib import Path
from subprocess import check_output
from tempfile import TemporaryDirectory
import sys

from google import protobuf
from google.protobuf.internal import api_implementation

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

    for pad in (5, 6):
        pair = bytes.fromhex("81 82 83 84 85 86 07 88 89 8a 8b 8c 8d 8e 8f 10")
        nine = b"\xff" * 8 + b"\x7f"
        payload = pair + nine * 2 + b"\xff" * 9 + b"\x01" * (1 + pad)
        values = [30993834623233, 1161427776480380040, 2**63 - 1, 2**63 - 1, -1] + [1] * pad
        for edit in (False, True):
            if edit:
                payload += b"*"
                values.append(42)
            wire = bytes([0xe2, 4, len(payload)]) + payload
            decoded = check_output([*proto, f"--decode={message}"], input=wire)
            if decoded.splitlines() != [f"packed_int64: {v}".encode() for v in values]:
                raise ValueError(f"protoc values differ for {wire.hex()}")
            if check_output([*proto, f"--encode={message}"], input=decoded) != wire:
                raise ValueError("protoc round trip")
            parsed = TestAllTypesProto3.FromString(wire)
            if list(parsed.packed_int64) != values or parsed.SerializeToString() != wire:
                raise ValueError("upb round trip")
            print(f"{len(payload)} payload bytes, {len(values)} values, edit={edit} OK")
