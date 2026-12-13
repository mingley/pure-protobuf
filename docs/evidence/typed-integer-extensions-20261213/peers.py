"""Exchange integer extension values among protoc, a Google Python backend and pbrs."""
import json
from pathlib import Path
import shutil
from subprocess import check_output
import sys
from tempfile import TemporaryDirectory

from google import protobuf
from google.protobuf.internal.api_implementation import Type

if (check_output(["protoc", "--version"]).strip(), protobuf.__version__) != (b"libprotoc 35.1", "7.35.1"):
    sys.exit("Use protoc 35.1 and Python protobuf 7.35.1.")
if Type() not in ("python", "upb"):
    sys.exit("Select the python or upb backend.")

fixtures = Path("tests/fixtures/edition2024")
proto = ["protoc", f"-I{fixtures}", "integer_extensions.proto"]
names = ("delta", "offset", "mask", "bits", "error", "shift")
defaults = (-17, -1234567890123, 2**32 - 1, 2**64 - 1, -(2**31), -(2**63))


def build(name, *args):
    output = check_output(["cargo", "build", "--message-format=json", "--bin", name, *args])
    binaries = [r["executable"] for r in map(json.loads, output.splitlines())
                if r["reason"] == "compiler-artifact" and r["target"]["name"] == name]
    binary, = binaries
    return binary


def cpp(text):
    return check_output([*proto, "--encode=integers.Sample"], input=text)


with TemporaryDirectory() as directory:
    work = Path(directory)
    plugin = build("protoc-gen-pbrs", "--locked", "-p", "pbrs")
    fds = work / "integer_extensions.fds"
    check_output([*proto, "--plugin=protoc-gen-pbrs=" + plugin,
                  f"--pbrs_out={work}", f"--python_out={work}", f"--descriptor_set_out={fds}",
                  *(f"--pbrs_opt=typed_extension=integers.{n}" for n in names)])
    if fds.read_bytes() != (fixtures / fds.name).read_bytes():
        raise ValueError("fixture descriptor changed")
    sys.path.insert(0, directory)
    import integer_extensions_pb2 as pb

    shutil.copyfile(Path(__file__).with_name("peer.rs"), work / "peer.rs")
    shutil.copyfile("Cargo.lock", work / "Cargo.lock")
    manifest = work / "Cargo.toml"
    manifest.write_text(
        '[workspace]\n[package]\nname = "integer-peer"\nversion = "0.0.0"\nedition = "2024"\n'
        '[[bin]]\nname = "peer"\npath = "peer.rs"\n'
        '[dependencies]\npbrs = { path = ' + json.dumps(str(Path.cwd())) + ' }\n'
    )
    rust = build("peer", "--manifest-path", manifest)
    fields = [getattr(pb, name) for name in names]
    for case, row in (
        ("absent", None),
        ("defaults", defaults),
        ("zero", (0,) * 6),
        ("mixed", (-1, -2, 0x01234567, 0xfedcba9876543210, -2, -1)),
        ("low", (-(2**31), -(2**63), 0, 0, -(2**31), -(2**63))),
        ("high", (2**31 - 1, 2**63 - 1, 2**32 - 1, 2**64 - 1, 2**31 - 1, 2**63 - 1)),
    ):
        text = b""
        message = pb.Sample()
        if row is not None:
            for name, field, value in zip(names, fields, row, strict=True):
                text += f"[integers.{name}]: {value}\n".encode()
                message.Extensions[field] = value
        canonical = cpp(text)
        for source, wire in (("C++", canonical), (Type(), message.SerializeToString())):
            result = check_output([rust], input=wire)
            parsed = pb.Sample.FromString(result)
            returned = check_output([*proto, "--decode=integers.Sample"], input=result)
            if result != canonical or cpp(returned) != canonical:
                raise ValueError((case, source, result.hex(), canonical.hex()))
            for key, expected in zip(fields, row or defaults, strict=True):
                if parsed.HasExtension(key) != (row is not None) or parsed.Extensions[key] != expected:
                    raise ValueError((case, source, key.full_name))
        print(case, Type(), "and C++ agree", canonical.hex())

    # Use the same mixed records as integer_updates_respect_wire_types_and_order.
    # Compare peer interpretations even if edits reorder known and unknown fields.
    mixed = bytes.fromhex("08 04 1d 01000000 08 8180808010 0d 0b000000 1d 02000000 18 03 78 07")
    decode = [*proto, "--decode=integers.Sample"]
    retained = b"1: 0x0000000b\n3: 3\n15: 7\n"
    before = b"[integers.delta]: -1\n[integers.mask]: 2\n" + retained
    original = pb.Sample.FromString(mixed)
    if (check_output(decode, input=mixed) != before or
            (original.Extensions[pb.delta], original.Extensions[pb.mask]) != (-1, 2)):
        raise ValueError("mixed input")
    original.Extensions[pb.delta] = -3
    original.ClearExtension(pb.mask)
    for source, wire in (("pbrs", check_output([rust, "edit"], input=mixed)),
                         (Type(), original.SerializeToString())):
        edited = pb.Sample.FromString(wire)
        if (check_output(decode, input=wire) != b"[integers.delta]: -3\n" + retained or
                edited.Extensions[pb.delta] != -3 or edited.HasExtension(pb.mask)):
            raise ValueError((source, "edited records", wire.hex()))
        print("edited", source, wire.hex())
