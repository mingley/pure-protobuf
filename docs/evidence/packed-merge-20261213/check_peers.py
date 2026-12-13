"""Check the frozen Rust codegen_compat fixture against both Google decoders."""
import subprocess
import tempfile
from pathlib import Path

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError

SPLIT = bytes.fromhex("32 01 2a 32 02 80 01 32 01 07")
MERGED = bytes.fromhex("32 04 2a 80 01 07")
TRUNCATED = bytes.fromhex("32 01 2a 32 01 80 32 01 07")


def check(version, directory):
    schema = Path("tests/fixtures/codegen-compat", version)
    command = ["protoc", "-I", str(schema), "compat.proto"]
    desc = directory / "schema.pb"
    subprocess.run([*command, f"--descriptor_set_out={desc}"], check=True)
    file, = descriptor_pb2.FileDescriptorSet.FromString(desc.read_bytes()).file
    # Give each revision its own pool since the full message name is unchanged.
    pool = descriptor_pool.DescriptorPool()
    pool.Add(file)
    name = "compat.CompatMessage"
    message = message_factory.GetMessageClass(pool.FindMessageTypeByName(name))
    example = message.FromString(SPLIT)
    if list(example.scores) != [42, 128, 7] or example.SerializeToString() != MERGED:
        raise ValueError(f"{version} upb merge")
    decode = [*command, "--decode=" + name]
    text = subprocess.check_output(decode, input=SPLIT)
    if subprocess.check_output([*command, "--encode=" + name], input=text) != MERGED:
        raise ValueError(f"{version} protoc merge")
    bad = subprocess.run(decode, input=TRUNCATED, capture_output=True)
    if bad.returncode != 1 or b"Failed to parse input" not in bad.stderr:
        raise ValueError(f"{version} protoc rejection")
    try:
        message.FromString(TRUNCATED)
    except DecodeError:
        print(version, "protoc and Python upb merged three runs and rejected a truncated second run")
        return
    raise ValueError(f"{version} upb rejection")


if __name__ == "__main__":
    if (subprocess.check_output(["protoc", "--version"]).strip(), protobuf.__version__,
            api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
        raise SystemExit("Use protoc 35.1 with Python protobuf 7.35.1 and upb.")
    with tempfile.TemporaryDirectory() as tmp:
        for version in ("v1", "v2"):
            check(version, Path(tmp))
