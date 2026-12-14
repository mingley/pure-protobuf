"""Serialize all one- and two-byte integer payloads in a shared-size frame."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError


def cases():
    for field in range(75, 81):
        for byte in range(256):
            yield field, bytes([byte]), byte in (0, 1, 127, 128, 255)
    edges = {0, 1, 2, 7, 126, 127, 128, 129, 172, 254, 255}
    for pair in range(65536):
        payload = pair.to_bytes(2, "big")
        yield 75, payload, set(payload) <= edges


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

    for field, payload, check_cpp in cases():
        tag = (field << 3) | 2
        # Repeat a scalar to cross the sharing boundary without retaining a sibling.
        wire = bytes([128 | (tag & 127), tag >> 7, len(payload)]) + payload + bytes([8, 1])*512
        try:
            expected = Message.FromString(wire).SerializeToString(deterministic=True)
        except DecodeError:
            expected = None
        if (expected is None) != (payload[-1] >= 128):
            raise ValueError((field, payload))
        if check_cpp:
            text = subprocess.run([*command, f"--decode={name}"], input=wire, capture_output=True)
            if expected is None:
                if text.returncode == 0 or b"Failed to parse input" not in text.stderr:
                    raise ValueError((field, payload))
            else:
                text.check_returncode()
                cpp = subprocess.check_output([*command, f"--encode={name}"], input=text.stdout)
                if cpp != expected:
                    raise ValueError((field, payload))
        print("error" if expected is None else expected.hex())
