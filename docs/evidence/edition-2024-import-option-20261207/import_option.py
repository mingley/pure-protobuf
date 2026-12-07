"""Generate a standalone Rust consumer and verify an Edition 2024 option import with official peers."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess

from google.protobuf import descriptor_pb2, descriptor_pool, message_factory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("protoc", type=Path)
    parser.add_argument("protoc_include", type=Path)
    parser.add_argument("plugin", type=Path, help="protoc-gen-pbrs from the candidate")
    parser.add_argument("pbrs", type=Path, help="unpacked candidate containing Cargo.toml")
    parser.add_argument("output", type=Path, help="a new directory")
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    out = args.output.resolve()
    src = out / "src"
    out.mkdir()
    src.mkdir()
    base = [args.protoc.resolve(), "-I", here / "proto", "-I", args.protoc_include.resolve()]
    assert subprocess.check_output([base[0], "--version"], text=True).strip() == "libprotoc 35.1"
    fds = out / "item.fds"
    subprocess.run(
        [*base, "--include_imports", "--retain_options", f"--descriptor_set_out={fds}",
         f"--plugin=protoc-gen-pbrs={args.plugin.resolve()}", f"--pbrs_out={src}", "item.proto"],
        check=True,
    )
    # Invalid ordinary type use fails in the compiler before generation.
    check = [*base, "-I", out, f"--descriptor_set_out={out / 'control.fds'}"]
    failure = subprocess.run([*check, "invalid.proto"], capture_output=True, text=True)
    assert failure.returncode != 0 and '"label.OptionOnlyType"' in failure.stderr
    assert 'not imported by "invalid.proto"' in failure.stderr
    regular = (here / "proto" / "invalid.proto").read_text().replace("import option", "import")
    (out / "regular.proto").write_text(regular)
    subprocess.run([*check, "regular.proto"], check=True)

    descriptors = descriptor_pb2.FileDescriptorSet.FromString(fds.read_bytes())
    pool = descriptor_pool.DescriptorPool()
    for file in descriptors.file:
        pool.AddSerializedFile(file.SerializeToString())
    file = next(file for file in descriptors.file if file.name == "item.proto")
    assert file.edition == descriptor_pb2.EDITION_2024
    assert not file.dependency and list(file.option_dependency) == ["options.proto"]
    options = message_factory.GetMessageClass(pool.FindMessageTypeByName("google.protobuf.FileOptions"))
    extension = pool.FindExtensionByName("label.build_label")
    assert options.FromString(file.options.SerializeToString()).Extensions[extension] == "edition-gate"

    cls = message_factory.GetMessageClass(pool.FindMessageTypeByName("inventory.Item"))
    for present, wire in ((False, b""), (True, bytes.fromhex("0800"))):
        text = b"quantity: 0\n" if present else b""
        encoded = subprocess.check_output([*base, "--encode=inventory.Item", "item.proto"], input=text)
        assert encoded == wire
        item = cls.FromString(wire)
        assert item.HasField("quantity") == present and item.SerializeToString() == wire

    shutil.copyfile(here / "consumer.rs", src / "main.rs")
    core = json.dumps(str(args.pbrs.resolve()))
    (out / "Cargo.toml").write_text(
        '[package]\nname = "edition-option-check"\nversion = "0.0.0"\nedition = "2024"\n'
        f'\n[dependencies]\npbrs = {{ path = {core} }}\n\n[workspace]\n'
    )


if __name__ == "__main__":
    main()
