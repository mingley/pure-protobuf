"""Pass protoc's packed field through the generated Rust and Python parsers."""
import json
import shutil
from pathlib import Path
from subprocess import check_output, run
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

schema = Path("tests/frontend_corpus/proto/protobuf")
proto = ["protoc", "-I", schema, "google/protobuf/test_messages_proto3.proto"]
name = "protobuf_test_messages.proto3.TestAllTypesProto3"


def encode(values):
    text = "".join(f"packed_int64: {v}\n" for v in values).encode()
    return check_output([*proto, "--encode=" + name], input=text)


def consumer(output):
    # Cargo handles the generated runtime's transitive libraries and compiler flags.
    work = Path(output)
    shutil.copyfile("Cargo.lock", work / "Cargo.lock")
    shutil.copyfile(Path(__file__).with_name("peer.rs"), work / "peer.rs")
    manifest = work / "Cargo.toml"
    manifest.write_text(
        '[workspace]\n[package]\nname = "packed-peer"\nversion = "0.0.0"\nedition = "2024"\n'
        '[[bin]]\nname = "peer"\npath = "peer.rs"\n[dependencies]\n'
        'pbrs = { path = ' + json.dumps(str(Path.cwd())) + ' }\n'
    )
    info = check_output(["cargo", "build", "--manifest-path", manifest, "--message-format=json"])
    records = (json.loads(line) for line in info.splitlines())
    binary, = (r["executable"] for r in records if r["reason"] == "compiler-artifact" and r["target"]["name"] == "peer")
    return binary


with TemporaryDirectory() as output:
    rust = consumer(output)
    check_output([*proto, f"--python_out={output}"])
    sys.path.insert(0, str(Path(output, "google/protobuf")))
    from test_messages_proto3_pb2 import TestAllTypesProto3
    from google.protobuf.message import DecodeError

    for n in (126, 127, 128):
        nine = [0x0123456789ABCD00 + i for i in range(n)]
        six = [0x000876543200 + i for i in range(128)]
        for values, index in ((six + nine, 128), (nine + six, n)):
            wire = encode(values)
            message = TestAllTypesProto3.FromString(wire)
            if list(message.packed_int64) != values:
                raise ValueError(("read", n, index))
            values[index] = message.packed_int64[index] = -1
            expected = encode(values)
            if (message.SerializeToString() != expected
                    or check_output([rust, str(index)], input=wire) != expected):
                raise ValueError(("edit", n, index))

        # In the nine-byte-first order, remove or corrupt the final terminator.
        size = 9 * n - 1
        truncated = wire[:2] + bytes([128 | (size & 127), size >> 7]) + wire[4:4 + size] + b"\x08\x01"
        overflow = bytearray(wire)
        overflow[4 + size] |= 128
        for bad in (truncated, overflow):
            result = run([*proto, "--decode=" + name], input=bad, capture_output=True)
            if result.returncode != 1 or b"Failed to parse input" not in result.stderr:
                raise ValueError(("protoc accepted malformed input", n))
            if run([rust, str(n)], input=bad).returncode != 2:
                raise ValueError(("Rust rejection", n))
            try:
                TestAllTypesProto3.FromString(bad)
            except DecodeError:
                continue
            raise ValueError(("upb accepted malformed input", n))
print("protoc, Python upb, parse and parse_bytes passed 6 reads, 6 edits and 6 rejections")
