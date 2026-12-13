"""Compile the guide as a standalone consumer, then compare its wire output."""
from pathlib import Path
from subprocess import check_call, check_output
from tempfile import TemporaryDirectory
import os
import shutil
import sys
import tarfile
from io import BytesIO

from google import protobuf
from google.protobuf.internal import api_implementation

study = Path(__file__).resolve().parent
root = study.parents[2]
source = "411e2936eabade84ce85106332051341cee42f2c"
fixture = "rust/test/extensions.proto"
ref = study.parent / "reflection-person-20261207"
assert check_output(["protoc", "--version"]).strip() == b"libprotoc 35.1"
assert (protobuf.__version__, api_implementation.Type()) == ("7.35.1", "upb")
# Expanded and packed runs, empty runs, integer bounds, repeated zeros and
# a same-number fixed32 record between compatible occurrences.
inputs = [
    "", "8a3200", "8832018a320202038a3200883204",
    "8a320bffffffffffffffffff01008832058a320106",
    "8832008a32008a320fffffffffffffffffff01ffffffff07883280808080f8ffffffff01",
    "8a3201008a32008832008a320100", "8832018a320202038d3201020304883204",
]
with TemporaryDirectory() as folder:
    work = Path(folder)
    archive = check_output(["git", "-C", root, "archive", source, "Cargo.toml", "build.rs",
                            "README.md", "src", "vendor/google/conformance_fds.bin",
                            "vendor/google/" + fixture])
    with tarfile.open(fileobj=BytesIO(archive)) as tar:
        tar.extractall(work / "pbrs-0.2.4", filter="data")
    shutil.copyfile(ref / "consumer.toml", work / "Cargo.toml")
    shutil.copyfile(ref / "consumer.lock", work / "Cargo.lock")
    chapter = (root / "docs/guides/codegen.md").read_text().split("### Read and append a repeated extension\n")[1]
    code = chapter.split("```rust\n")[1].split("```")[0]
    (work / "src").mkdir()
    (work / "src/main.rs").write_text(code + (study / "extension.rs").read_text())
    os.chdir(work)
    proto = ["protoc", "-Ipbrs-0.2.4/vendor/google", fixture]
    check_call([*proto, "--descriptor_set_out=extensions.fds", "--python_out=."])
    sys.path.insert(0, str(work / "rust/test"))
    import extensions_pb2 as pb
    key = pb.repeated_i32_extension
    files = [f"case{i}" for i in range(len(inputs))]
    for name, wire in zip(files, inputs, strict=True):
        Path(name).write_bytes(bytes.fromhex(wire))
    check_call(["cargo", "run", "--locked", "--", *files])
    host = "third_party_protobuf_rust_test.TestExtensions"
    for name in files:
        original = Path(name).read_bytes()
        message = pb.TestExtensions.FromString(original)
        expected = list(message.Extensions[key])
        for kind in ("before", "after", "clear"):
            if kind == "after":
                message.Extensions[key].append(-7)
            if kind == "clear":
                message.ClearExtension(key)
            actual = Path(f"{name}.{kind}").read_bytes()
            assert actual == message.SerializeToString(deterministic=True), (name, kind, actual.hex())
            if name != files[-1]:
                # Text format cannot round-trip unknown records.
                wire = original if kind == "before" else actual
                text = check_output([*proto, "--decode=" + host], input=wire)
                assert check_output([*proto, "--encode=" + host], input=text) == actual
        print(name, expected, "clear retained", actual.hex() or "no fields")
