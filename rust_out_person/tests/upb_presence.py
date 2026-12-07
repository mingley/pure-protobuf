"""Check the generated Rust presence regression's wire fixtures with official Python upb."""

import argparse
from pathlib import Path
import struct

from google.protobuf import __version__, descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("descriptors", type=Path)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    assert (__version__, Type()) == (args.version, "upb")
    pool = descriptor_pool.DescriptorPool()
    for file in descriptor_pb2.FileDescriptorSet.FromString(args.descriptors.read_bytes()).file:
        pool.Add(file)

    def message(name):
        return message_factory.GetMessageClass(pool.FindMessageTypeByName(name))

    person = message("example.Person")
    wire = bytes.fromhex("080012001a0022002a040a0010003200980607")
    source = person.FromString(wire)
    assert source.SerializeToString(deterministic=True) == wire[4:]
    assert source.ByteSize() == len(wire) - 4
    dest = person(id=7, name="keep", email="old")
    dest.address.city = "keep"
    dest.MergeFrom(source)
    assert (dest.id, dest.name, dest.email) == (7, "keep", "")
    assert dest.HasField("email") and dest.address.city == "keep"
    assert list(dest.tags) == [""] and dict(dest.scores) == {"": 0}
    assert dest.SerializeToString(deterministic=True).endswith(bytes.fromhex("980607"))
    dest.MergeFromString(wire)
    assert (dest.id, dest.name, list(dest.tags)) == (0, "", ["", ""])
    setters = person(id=7, name="old")
    setters.id = 0
    setters.name = ""
    assert setters.ByteSize() == 0 and setters.SerializeToString() == b""

    scalars = message("cases.Scalars")
    value = scalars.FromString(bytes.fromhex("08001000180020002800310000000000000000"))
    assert value.ByteSize() == 0 and value.SerializeToString() == b""
    value.lat = -0.0
    negative_zero = bytes.fromhex("310000000000000080")
    assert value.SerializeToString() == negative_zero and value.ByteSize() == len(negative_zero)
    assert struct.pack("<d", scalars.FromString(negative_zero).lat) == negative_zero[1:]
    for name, raw, expected in [
        ("cases.Blob", "0a00", ""),
        ("cases.Result", "0a00", "0a00"),
        ("cases.Ids", "0a0100", "0a0100"),
    ]:
        decoded = message(name).FromString(bytes.fromhex(raw))
        assert decoded.SerializeToString().hex() == expected
        assert decoded.ByteSize() == len(expected) // 2
    print(f"protobuf {__version__} upb presence checks passed")


if __name__ == "__main__":
    main()
