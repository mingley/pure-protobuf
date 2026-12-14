"""Check the public storage test fixtures against protoc and Python upb."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

version = subprocess.check_output(["protoc", "--version"]).strip()
if (version, protobuf.__version__, api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

command = ["protoc", "-I", "tests/frontend_corpus/proto/protobuf",
           "google/protobuf/test_messages_proto3.proto"]
name = "protobuf_test_messages.proto3.TestAllTypesProto3"
zero = bytes.fromhex("e2 04 00")
seven = bytes.fromhex("e2 04 01 07")
empty = bytes.fromhex("da 04 00 9a 05 80 00")
valid = [(run * n, b"") for n in (1, 8)
         for run in (zero, bytes.fromhex("da 04 80 00"), bytes.fromhex("9a 05 00"))]
valid += [
    (zero * 8 + seven, seven),
    (empty + bytes.fromhex("da 04 01 07") + empty + bytes.fromhex("da 04 01 09 08 03"),
     bytes.fromhex("08 03 da 04 02 07 09")),
]
bad = [empty + bytes.fromhex(wire) for wire in ("da 04 80", "9a 05 04 01", "9a 05 01 01")]
bad.append(8 * zero + bytes.fromhex("e2 04 01 80"))

with TemporaryDirectory() as temp:
    subprocess.run([*command, f"--python_out={temp}"], check=True)
    sys.path.insert(0, str(Path(temp, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3 as Message

    for wire, expected in valid:
        text = subprocess.check_output([*command, f"--decode={name}"], input=wire)
        encoded = subprocess.check_output([*command, f"--encode={name}"], input=text)
        if encoded != expected or Message.FromString(wire).SerializeToString() != expected:
            raise ValueError(f"canonical output mismatch for {wire.hex()}")
    for wire in bad:
        result = subprocess.run([*command, f"--decode={name}"], input=wire, capture_output=True)
        if result.returncode == 0 or b"Failed to parse input" not in result.stderr:
            raise ValueError(f"unexpected protoc result for {wire.hex()}")
        try:
            Message.FromString(wire)
        except DecodeError:
            continue
        raise ValueError(f"upb accepted {wire.hex()}")
    print(f"protoc and upb agreed on {len(valid)} canonical outputs and {len(bad)} errors")
    message = Message(packed_int32=[7], packed_sfixed32=[23])
    before = message.SerializeToString()
    message.MergeFromString(empty)
    if message.SerializeToString() != before:
        raise ValueError("empty merge changed the populated message")
    print("upb preserved the populated fields on merge")
