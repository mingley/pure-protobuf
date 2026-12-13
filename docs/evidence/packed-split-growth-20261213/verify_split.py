"""Replay the packed_split_growth integration test with two Google decoders."""
from pathlib import Path
import subprocess
import sys
import tempfile

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-tail-20261213"))
from check_peers import PROTO, NAME, encode


def check(work):
    versions = (subprocess.check_output(["protoc", "--version"]).strip(),
                protobuf.__version__, api_implementation.Type())
    if versions != (b"libprotoc 35.1", "7.35.1", "upb"):
        raise ValueError(versions)
    subprocess.run([*PROTO, f"--python_out={work}"], check=True)
    sys.path.insert(0, str(work / "google/protobuf"))
    from test_messages_proto3_pb2 import TestAllTypesProto3

    decode = [*PROTO, "--decode=" + NAME]
    wire = bytes.fromhex("e2 04 03 01 02 03 e2 04 03 82 00 03")
    merged = bytes.fromhex("e2 04 05 01 02 03 02 03")
    values = [1, 2, 3, 2, 3]
    text = subprocess.check_output(decode, input=wire)
    if encode(values) != merged or subprocess.check_output([*PROTO, "--encode=" + NAME], input=text) != merged:
        raise ValueError("protoc merge")
    message = TestAllTypesProto3.FromString(wire)
    if list(message.packed_int64) != values or message.SerializeToString() != merged:
        raise ValueError("upb merge")
    bad = bytes.fromhex("e2 04 03 01 02 80 e2 04 03 01 02 03")
    result = subprocess.run(decode, input=bad, capture_output=True)
    if result.returncode != 1 or b"Failed to parse input" not in result.stderr:
        raise ValueError("protoc rejection")
    try:
        TestAllTypesProto3.FromString(bad)
    except DecodeError:
        print("protoc and Python upb merged five values and rejected a split varint")
        return
    raise ValueError("upb accepted the split varint")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        check(Path(temp))
