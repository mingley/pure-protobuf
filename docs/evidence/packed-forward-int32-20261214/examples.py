"""Cross-check the two generated wire examples with Google upb and C++."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation

command = ["protoc", "-I", "tests/frontend_corpus/proto/protobuf",
           "google/protobuf/test_messages_proto3.proto"]
name = "protobuf_test_messages.proto3.TestAllTypesProto3"
version = subprocess.check_output(["protoc", "--version"]).strip()
if (version, protobuf.__version__, api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")
with TemporaryDirectory() as tmp:
    subprocess.run([*command, f"--python_out={tmp}"], check=True)
    sys.path.insert(0, str(Path(tmp, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3 as Message

    enum = bytes.fromhex("c20504 01 8001 00")
    mixed = bytes.fromhex("da040b 07 8100 8001 ffffffff0f 00")
    fixed = bytes.fromhex("da040f 07 01 8001 ffffffffffffffffff01 00")
    for wire, expected in ((enum, enum), (mixed, fixed)):
        msg = Message.FromString(wire)
        assert msg.SerializeToString(deterministic=True) == expected
        text = subprocess.check_output([*command, f"--decode={name}"], input=wire)
        assert subprocess.check_output([*command, f"--encode={name}"], input=text) == expected
        print(text.decode().strip())
