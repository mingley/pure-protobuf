"""Compare generated Rust reads and edits with protoc and Python upb on short tails."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from google import protobuf
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

HERE = Path(__file__).resolve().parent
SCHEMA = "tests/frontend_corpus/proto/protobuf"
PROTO = ["protoc", "-I", SCHEMA, "google/protobuf/test_messages_proto3.proto"]
NAME = "protobuf_test_messages.proto3.TestAllTypesProto3"


def rust_peer(work):
    build = subprocess.check_output(
        ["cargo", "build", "--locked", "-p", "pbrs", "--lib", "--message-format=json"]
    )
    # Cargo may place each dependency in its own output directory.
    artifacts = [r for r in map(json.loads, build.splitlines())
                 if r["reason"] == "compiler-artifact"]
    directories = {Path(file).parent for r in artifacts for file in r["filenames"]}
    deps = [f"-Ldependency={path}" for path in sorted(directories)]
    library, = (
        Path(file) for record in artifacts if record["target"]["name"] == "pbrs"
        for file in record["filenames"] if file.endswith(".rlib")
    )
    exe = work / "peer"
    source = HERE.parent / "packed-prefix-20261213" / "peer.rs"
    subprocess.run(["rustc", "--edition=2024", source, "--extern", f"pbrs={library}",
                    *deps, "-o", exe], check=True)
    return exe


def encode(ids):
    text = "".join(f"packed_int64: {v}\n" for v in ids)
    return subprocess.check_output([*PROTO, "--encode=" + NAME], input=text.encode())


def check(work):
    if (subprocess.check_output(["protoc", "--version"]).strip(), protobuf.__version__,
            api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
        sys.exit("Use protoc 35.1 with Python protobuf 7.35.1 and upb.")
    rust = rust_peer(work)
    subprocess.run([*PROTO, f"--python_out={work}"], check=True)
    sys.path.insert(0, str(work / "google/protobuf"))
    from test_messages_proto3_pb2 import TestAllTypesProto3

    for tail in range(1, 16):
        values = [-1, -2, -(1 << 63), -3, *range(tail)]
        wire = encode(values)
        msg = TestAllTypesProto3.FromString(wire)
        if list(msg.packed_int64) != values:
            raise ValueError(("read", tail))
        values[-1] = msg.packed_int64[-1] = -1
        expected = encode(values)
        edited = subprocess.check_output([rust, str(len(values) - 1)], input=wire)
        if edited != expected or msg.SerializeToString() != expected:
            raise ValueError(("edit", tail))

        # End the packed payload mid-value. A following valid field must
        # never supply the missing terminator.
        bad = wire[:-1] + bytes([wire[-1] | 128, 8, 1])
        decoded = subprocess.run([*PROTO, "--decode=" + NAME], input=bad, capture_output=True)
        if decoded.returncode != 1 or b"Failed to parse input" not in decoded.stderr:
            raise ValueError(("protoc rejection", tail))
        if subprocess.run([rust, "0"], input=bad).returncode != 2:
            raise ValueError(("Rust rejection", tail))
        try:
            TestAllTypesProto3.FromString(bad)
        except DecodeError:
            continue
        raise ValueError(("upb accepted a truncated tail", tail))
    print("protoc, Python upb, parse and parse_bytes passed 15 reads, edits and rejections")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory))
