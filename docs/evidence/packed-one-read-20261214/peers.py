"""Check all one-byte payloads for the six generated packed integer fields."""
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

    for number in range(75, 81):
        field = Message.DESCRIPTOR.fields_by_number[number].name
        tag = (number << 3) | 2
        for byte in range(256):
            wire = bytes([128 | (tag & 127), tag >> 7, 1, byte])
            decoded = subprocess.run([*command, f"--decode={name}"], input=wire, capture_output=True)
            try:
                message = Message.FromString(wire)
            except DecodeError:
                if byte < 128 or decoded.returncode == 0 or b"Failed to parse input" not in decoded.stderr:
                    raise ValueError((field, byte))
                print("error")
            else:
                decoded.check_returncode()
                cpp = subprocess.check_output([*command, f"--encode={name}"], input=decoded.stdout)
                if cpp != wire or message.SerializeToString(deterministic=True) != wire or byte >= 128:
                    raise ValueError((field, byte))
                value, = getattr(message, field)
                print(value)
