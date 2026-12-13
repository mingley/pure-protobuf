"""Exchange the original Google float extensions via C++, Python upb and Rust."""
import json
from pathlib import Path
import shutil
import struct
from subprocess import check_output
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool
from google.protobuf.internal import api_implementation

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__,
        api_implementation.Type()) != (b"libprotoc 35.1", "7.35.1", "upb"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1 with upb.")

package = "third_party_protobuf_rust_test"
host = package + ".TestExtensions"
proto = ["protoc", "-Ivendor/google", "rust/test/extensions.proto"]


def build(name, *args):
    output = check_output(["cargo", "build", "--message-format=json", "--bin", name, *args])
    records = (json.loads(line) for line in output.splitlines())
    binary, = (r["executable"] for r in records if r["reason"] == "compiler-artifact"
               and r["target"]["name"] == name)
    return binary


def exchange(rust, pb, source, wire, expected):
    result = check_output([rust], input=wire)
    if result != expected:
        raise ValueError((source, result.hex(), expected.hex()))
    parsed = pb.TestExtensions.FromString(result)
    for key in (pb.f32_extension, pb.f64_extension):
        if not parsed.HasExtension(key):
            raise ValueError((source, "missing", key.full_name))
    values = parsed.Extensions
    if struct.pack("<fd", values[pb.f32_extension], values[pb.f64_extension]) != result[1:5] + result[6:]:
        raise ValueError((source, "upb changed bits"))
    text = check_output([*proto, "--decode=" + host], input=result)
    if source == "payload":
        # C++ text can convey the classification but has no payload syntax.
        if text.count(b"]: nan") != 2:
            raise ValueError(text)
    elif check_output([*proto, "--encode=" + host], input=text) != expected:
        raise ValueError((source, "C++ text round trip"))
    print(f"{source} -> pbrs -> C++ and upb passed, {wire.hex()} -> {result.hex()}")


def compare_defaults(work):
    # A raw descriptor can carry a decimal beyond f32's own precision.
    (work / "probe.proto").write_text(
        'edition = "2024"; package probe; message Host { extensions 10 to max; } '
        'extend Host { float sample = 10 [default = 1]; }'
    )
    fds = work / "defaults.fds"
    check_output(["protoc", f"-I{work}", "probe.proto", f"--descriptor_set_out={fds}"])
    parse = descriptor_pb2.FileDescriptorSet.FromString
    files = parse(fds.read_bytes())
    for raw in ("1.0000000596046448", "3.4028235e+38", "1e39", "1.40129846e-45", "-0"):
        files.file[0].extension[0].default_value = raw
        fds.write_bytes(files.SerializeToString())
        out = work / "normalized.fds"
        check_output(["protoc", f"--descriptor_set_in={fds}", "probe.proto", f"--descriptor_set_out={out}"])
        cpp = parse(out.read_bytes()).file[0].extension[0].default_value
        pool = descriptor_pool.DescriptorPool()
        try:
            pool.Add(files.file[0])
        except TypeError as error:
            if "default" not in str(error):
                raise
            upb = "rejected"
        else:
            upb = struct.pack(">f", pool.FindExtensionByName("probe.sample").default_value).hex()
        print(f"Descriptor {raw} -> protoc {cpp}, upb {upb}")


with TemporaryDirectory() as directory:
    work = Path(directory)
    plugin = build("protoc-gen-pbrs", "--locked", "-p", "pbrs")
    opts = ",".join(f"typed_extension={package}.{k}_extension" for k in ("f32", "f64"))
    check_output([*proto, "--plugin=protoc-gen-pbrs=" + plugin, f"--pbrs_out={work}",
                  "--pbrs_opt=" + opts, f"--python_out={work}"])
    sys.path.insert(0, str(work / "rust/test"))
    import extensions_pb2 as pb

    shutil.copyfile(Path(__file__).with_name("peer.rs"), work / "peer.rs")
    shutil.copyfile("Cargo.lock", work / "Cargo.lock")
    manifest = work / "Cargo.toml"
    manifest.write_text(
        '[workspace]\n[package]\nname = "float-peer"\nversion = "0.0.0"\nedition = "2024"\n'
        '[[bin]]\nname = "peer"\npath = "peer.rs"\n'
        '[dependencies]\npbrs = { path = ' + json.dumps(str(Path.cwd())) + ' }\n'
    )
    rust = build("peer", "--manifest-path", manifest)
    for f, d in ((-0.0, 0.0), (0.0, -0.0), (1.25, -2.5), (float("inf"), float("-inf"))):
        expected = b"\x75" + struct.pack("<f", f) + b"\x79" + struct.pack("<d", d)
        text = f"[{package}.f32_extension]: {f}\n[{package}.f64_extension]: {d}\n"
        cpp = check_output([*proto, "--encode=" + host], input=text.encode())
        message = pb.TestExtensions()
        message.Extensions[pb.f32_extension] = f
        message.Extensions[pb.f64_extension] = d
        exchange(rust, pb, "C++", cpp, expected)
        exchange(rust, pb, "upb", message.SerializeToString(deterministic=True), expected)
    nan = b"\x75" + struct.pack("<I", 0x7fc12345) + b"\x79" + struct.pack("<Q", 0xfff8000012345678)
    exchange(rust, pb, "payload", pb.TestExtensions.FromString(nan).SerializeToString(), nan)
    compare_defaults(work)
