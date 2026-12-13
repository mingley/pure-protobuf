"""Check the exact TestAllTypesProto3 fixtures used in repeated_storage.rs."""
from pathlib import Path
from subprocess import check_output, PIPE, run
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

command = ["protoc", "-I", "tests/frontend_corpus/proto/protobuf",
           "google/protobuf/test_messages_proto3.proto"]
name = "protobuf_test_messages.proto3.TestAllTypesProto3"
empty = bytes([0xe2, 4, 0])
seven = bytes([0xe2, 4, 1, 7])
with TemporaryDirectory() as output:
    check_output([*command, f"--python_out={output}"])
    sys.path.insert(0, str(Path(output, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3
    from google.protobuf.message import DecodeError

    for wire, expected in [(empty, b""), (8 * empty, b""), (8 * empty + seven, seven)]:
        decoded = check_output([*command, f"--decode={name}"], input=wire)
        encoded = check_output([*command, f"--encode={name}"], input=decoded)
        message = TestAllTypesProto3.FromString(wire)
        if encoded != expected or message.SerializeToString() != expected:
            raise ValueError("canonical bytes differ")
    bad = 8 * empty + seven[:-1] + b"\x80"
    result = run([*command, f"--decode={name}"], input=bad, stderr=PIPE, stdout=PIPE)
    if result.returncode == 0 or b"Failed to parse input" not in result.stderr:
        raise ValueError(result)
    try:
        TestAllTypesProto3.FromString(bad)
    except DecodeError:
        print("protoc and upb passed three valid inputs and rejected the truncated value")
    else:
        raise ValueError("upb accepted the truncated value")
