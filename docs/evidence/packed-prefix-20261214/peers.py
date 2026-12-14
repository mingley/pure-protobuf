"""Write canonical bytes or errors for all 65,536 two-byte inputs before a sibling."""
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

with TemporaryDirectory() as temp:
    subprocess.run([*command, f"--python_out={temp}"], check=True)
    sys.path.insert(0, str(Path(temp, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3 as Message

    # Use upb on every pair. Check protoc separately at both varint boundaries.
    edges = (0, 1, 2, 7, 126, 127, 128, 129, 172, 254, 255)
    for pair in range(65536):
        a, b = divmod(pair, 256)
        wire = bytes([0xda, 4, 2, a, b]) + bytes.fromhex("9a 05 04 01 00 00 00 da 04 01 09")
        try:
            result = Message.FromString(wire).SerializeToString(deterministic=True)
        except DecodeError:
            result = None
        if (result is None) != (b >= 128):
            raise ValueError(f"unexpected upb result for {a}, {b}")
        if a in edges and b in edges:
            decoded = subprocess.run([*command, f"--decode={name}"], input=wire, capture_output=True)
            if result is None:
                if decoded.returncode == 0 or b"Failed to parse input" not in decoded.stderr:
                    raise ValueError(f"protoc did not reject {a}, {b}")
            else:
                decoded.check_returncode()
                cpp = subprocess.check_output([*command, f"--encode={name}"], input=decoded.stdout)
                if cpp != result:
                    raise ValueError(f"protoc output mismatch for {a}, {b}")
        print("error" if result is None else result.hex())
