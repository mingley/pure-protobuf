"""Check the short_packed_varints generated reader examples with protoc and upb."""
import subprocess
import sys
import tempfile
from pathlib import Path

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-tail-20261213"))
from check_peers import PROTO, NAME, encode


def field(data):
    return bytes([0xe2, 4, len(data)]) + data


def check(work):
    versions = (subprocess.check_output(["protoc", "--version"]).strip(),
                protobuf.__version__, api_implementation.Type())
    if versions != (b"libprotoc 35.1", "7.35.1", "upb"):
        raise ValueError(versions)
    subprocess.run([*PROTO, f"--python_out={work}"], check=True)
    sys.path.insert(0, str(work / "google/protobuf"))
    from test_messages_proto3_pb2 import TestAllTypesProto3

    def verify(data, expected):
        result = subprocess.run([*PROTO, "--decode=" + NAME], input=data, capture_output=True)
        if expected is None:
            if result.returncode != 1 or b"Failed to parse input" not in result.stderr:
                raise ValueError(("protoc rejection", data))
            try:
                TestAllTypesProto3.FromString(data)
            except DecodeError:
                return
            raise ValueError(("upb rejection", data))
        result.check_returncode()
        msg = TestAllTypesProto3.FromString(data)
        canonical = encode(expected)
        if list(msg.packed_int64) != expected or msg.SerializeToString() != canonical:
            raise ValueError(("upb values", data))
        if subprocess.check_output([*PROTO, "--encode=" + NAME], input=result.stdout) != canonical:
            raise ValueError(("protoc values", data))

    for width in range(1, 10):
        verify(field(b"\x80" * (width - 1) + b"\x02"), [2 << (7 * (width - 1))])
        verify(field(b"\x80" * width) + field(b"\x01"), None)
    verify(field(b"\x80" * 8 + b"\x01\x02"), [1 << 56, 2])
    # These two Google peers drop bit 64. Both Rust readers reject it.
    verify(field(b"\x80" * 9 + b"\x02"), [0])
    print("protoc and upb passed 10 valid reads and 9 rejections. Overflow decoded as 0.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        check(Path(work))
