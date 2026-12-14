"""Generate packed int32 wire, canonical and edited bytes with Google's upb."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError


def varint(x):
    data = bytearray()
    while x >= 128:
        data.append((x & 127) | 128)
        x >>= 7
    data.append(x)
    return bytes(data)


def packed(payload):
    return varint((75 << 3) | 2) + varint(len(payload)) + payload


def cases():
    for n in (0, 1, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 64, 127, 128, 255, 512):
        data = bytes(i % 128 for i in range(n))
        yield packed(data), True, True
        yield packed(data[:8]) + packed(data[8:]), True, True
        yield packed(data + b"\x80"), False, True
        for pos in sorted({0, min(n, 8), n // 2, n}):
            for value in (127, 128, 16384, 2**31-1, 2**31, 2**32-1,
                          2**32, 2**32+7, 2**63, 2**64-1):
                payload = data[:pos] + varint(value) + data[pos:]
                yield packed(payload), True, n == 16
            # An overlong one, including in a run which normalizes to all short IDs.
            yield packed(data[:pos] + b"\x81\x00" + data[pos:]), True, n == 16


command = ["protoc", "-I", "tests/frontend_corpus/proto/protobuf",
           "google/protobuf/test_messages_proto3.proto"]
name = "protobuf_test_messages.proto3.TestAllTypesProto3"
version = subprocess.check_output(["protoc", "--version"]).strip()
if (version, protobuf.__version__, api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")
cpp = 0
with TemporaryDirectory() as tmp:
    subprocess.run([*command, f"--python_out={tmp}"], check=True)
    sys.path.insert(0, str(Path(tmp, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3 as Message

    for wire, valid, check_cpp in cases():
        try:
            msg = Message.FromString(wire)
            canonical = msg.SerializeToString(deterministic=True)
            msg.packed_int32.append(-1)
            edited = msg.SerializeToString(deterministic=True)
        except DecodeError:
            canonical = edited = None
        if valid != (canonical is not None):
            raise ValueError(wire)
        if check_cpp:
            text = subprocess.run([*command, f"--decode={name}"], input=wire, capture_output=True)
            if valid:
                text.check_returncode()
                if subprocess.check_output([*command, f"--encode={name}"], input=text.stdout) != canonical:
                    raise ValueError(wire)
            elif not text.returncode or b"Failed to parse input" not in text.stderr:
                raise ValueError(wire)
            cpp += 1
        print(wire.hex(), canonical.hex() if valid else "error",
              edited.hex() if valid else "error", sep=":")
print(f"protoc checked {cpp} rows", file=sys.stderr)
