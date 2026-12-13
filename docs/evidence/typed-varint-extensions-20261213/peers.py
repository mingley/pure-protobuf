"""Compile the guide and exchange Edition 2024 extensions with C++ and Python upb."""
import json
import os
from pathlib import Path
import re
import shutil
from subprocess import check_output
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal import api_implementation

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

proto = ["protoc", "-Ivendor/google", "rust/test/extensions.proto"]
package = "third_party_protobuf_rust_test"
host = package + ".TestExtensions"
values = dict(i32_extension=-1, i64_extension=-(1 << 63), u32_extension=(1 << 32) - 1,
              u64_extension=(1 << 64) - 1, bool_extension=True)
edited = dict(i64_extension=0, u32_extension=0, u64_extension=0, bool_extension=False)


def encode(fields):
    text = "".join(f"[{package}.{k}]: {str(v).lower()}\n" for k, v in fields.items())
    return check_output([*proto, "--encode=" + host], input=text.encode())


def build(name, *options):
    output = check_output(["cargo", "build", "--message-format=json", "--bin", name, *options])
    records = (json.loads(line) for line in output.splitlines())
    binary, = (r["executable"] for r in records if r["reason"] == "compiler-artifact"
               and r["target"]["name"] == name)
    return binary


with TemporaryDirectory() as directory:
    work = Path(directory)
    os.environ["PROTOC"] = shutil.which("protoc")
    plugin = build("protoc-gen-pbrs", "--locked", "-p", "pbrs")
    opts = ",".join(f"typed_extension={package}.{k}" for k in values)
    check_output([*proto, "--plugin=protoc-gen-pbrs=" + plugin, f"--pbrs_out={work}",
                  "--pbrs_opt=" + opts, f"--python_out={work}"])
    sys.path.insert(0, str(work / "rust/test"))
    import extensions_pb2 as pb

    # Compile the linked schema and both guide snippets with this checkout.
    guide = Path("docs/guides/codegen.md").read_text()
    section = guide.split("### Read and write typed extensions\n", 1)[1].split("\n### ", 1)[0]
    deps, builder, main = re.findall(r"```(?:toml|rust)\n(.*?)```", section, re.S)
    (work / "proto").mkdir()
    shutil.copyfile("docs/guides/typed-extensions/request.proto", work / "proto/request.proto")
    (work / "build.rs").write_text(builder)
    (work / "src").mkdir()
    (work / "src/main.rs").write_text(main)
    shutil.copyfile(Path(__file__).with_name("peer.rs"), work / "peer.rs")
    shutil.copyfile("Cargo.lock", work / "Cargo.lock")
    deps = deps.replace('"../pure-protobuf"', json.dumps(str(Path.cwd())))
    manifest = work / "Cargo.toml"
    manifest.write_text(
        '[workspace]\n[package]\nname = "extension-peer"\nversion = "0.0.0"\nedition = "2024"\n'
        '[[bin]]\nname = "guide"\npath = "src/main.rs"\n[[bin]]\nname = "peer"\npath = "peer.rs"\n'
        + deps
    )
    check_output(["cargo", "run", "--manifest-path", manifest, "--bin", "guide"])
    rust = build("peer", "--manifest-path", manifest, "--locked")
    print("Guide compiled and ran")

    message = pb.TestExtensions()
    for key, value in values.items():
        message.Extensions[getattr(pb, key)] = value
    for source, wire in [("C++", encode(values)), ("upb", message.SerializeToString(deterministic=True))]:
        result = check_output([rust], input=wire)
        if result != encode(edited):
            raise ValueError((source, "unexpected edited bytes", result.hex()))
        text = check_output([*proto, "--decode=" + host], input=result)
        if check_output([*proto, "--encode=" + host], input=text) != result:
            raise ValueError((source, "C++ round trip"))
        received = pb.TestExtensions.FromString(result)
        if received.HasExtension(pb.i32_extension):
            raise ValueError((source, "int32 not cleared"))
        for key, value in edited.items():
            field = getattr(pb, key)
            if not received.HasExtension(field) or received.Extensions[field] != value:
                raise ValueError((source, key, "missing or incorrect value"))
        print(f"{source} -> pbrs -> C++ and upb passed, {wire.hex()} -> {result.hex()}")
