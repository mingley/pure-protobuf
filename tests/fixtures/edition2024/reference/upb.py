"""Compare pinned Python/upb peers with the checked C++ CLOSED-enum vectors."""

import json
from pathlib import Path

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal import api_implementation
from google.protobuf.unknown_fields import UnknownFieldSet


ROOT = Path(__file__).resolve().parent.parent


def message_class(file_descriptor):
    pool = descriptor_pool.DescriptorPool()
    pool.Add(file_descriptor)
    return message_factory.GetMessageClass(pool.FindMessageTypeByName("cg14.reference.Cases"))


def known(message):
    marker = message.marker if message.HasField("marker") else None
    return (
        list(message.packed_values), list(message.expanded_values), dict(message.enum_map), marker
    )


def unknown(message):
    return [(f.field_number, f.wire_type, f.data) for f in UnknownFieldSet(message)]


def enum_values(fields, open_entry):
    values = []
    for number, wire_type, data in fields:
        if number in (1, 2) and wire_type == 0:
            values.append((number, data & 0xFFFFFFFF))  # Enums occupy 32 bits.
        elif number == 3 and wire_type == 2:
            entry = open_entry.FromString(data)
            values.append((number, entry.key, entry.value))
        else:
            raise AssertionError(f"unexpected unknown field {number}, wire type {wire_type}")
    return values


def run_case(name, record, closed, opened, open_entry):
    message = closed.FromString(bytes.fromhex(record["input"]))
    cpp_wire = bytes.fromhex(record["generated"])
    cpp = closed.FromString(cpp_wire)
    packed = json.loads(record["packed"])
    expanded = json.loads(record["expanded"])
    enum_map = {3: 1} if name == "map_mixed" else {}
    marker = 8 if name == "mixed" else None
    expected = packed, expanded, enum_map, marker
    assert known(message) == known(cpp) == expected, name

    original_unknown = unknown(message)
    cpp_unknown = unknown(cpp)
    cpp_text = ",".join(f"{n}:{d.hex() if w == 2 else d}" for n, w, d in cpp_unknown)
    assert f"[{cpp_text}]" == record["unknown"], name
    # Read each rejected map entry separately; two unknown entries can share a key.
    assert enum_values(original_unknown, open_entry) == enum_values(cpp_unknown, open_entry), name

    wire = message.SerializeToString(deterministic=True)
    reread = closed.FromString(wire)
    assert known(reread) == expected and unknown(reread) == original_unknown, name
    assert opened.FromString(wire) == opened.FromString(cpp_wire), name

    message.packed_values.append(1)
    message.expanded_values.append(0)
    # The rejected entries in both map cases use key 1.
    message.enum_map[1] = 1
    message.marker = 42
    edited = closed.FromString(message.SerializeToString(deterministic=True))
    edited_known = packed + [1], expanded + [0], {**enum_map, 1: 1}, 42
    assert known(edited) == edited_known, name
    assert unknown(edited) == original_unknown, name
    edited.DiscardUnknownFields()
    assert known(edited) == edited_known and not unknown(edited), name
    match = "same" if wire == cpp_wire else "different"
    print(f"{name} wire={wire.hex()} cpp={match}")


def main():
    if not __debug__:
        raise SystemExit("Run without -O to enable fixture assertions.")
    if protobuf.__version__ not in ("6.33.1", "7.36.1") or api_implementation.Type() != "upb":
        raise SystemExit("Use a pinned protobuf wheel (6.33.1 or 7.36.1) with the upb backend.")
    fds_bytes = (ROOT / "fds/closed_enum.fds").read_bytes()
    descriptor_set = descriptor_pb2.FileDescriptorSet.FromString(fds_bytes)
    file_descriptor, = descriptor_set.file
    assert file_descriptor.edition == descriptor_pb2.EDITION_2024
    closed = message_class(file_descriptor)
    fields = closed.DESCRIPTOR.fields_by_name
    assert fields["packed_values"].is_packed and not fields["expanded_values"].is_packed
    map_value = fields["enum_map"].message_type.fields_by_name["value"]
    for field in (fields["packed_values"], fields["expanded_values"], map_value):
        assert field.enum_type.is_closed

    # An otherwise-identical OPEN reader exposes every logical int32 enum value.
    file_descriptor.enum_type[0].options.features.enum_type = descriptor_pb2.FeatureSet.OPEN
    opened = message_class(file_descriptor)
    assert not opened.DESCRIPTOR.fields_by_name["packed_values"].enum_type.is_closed
    entry_descriptor = opened.DESCRIPTOR.fields_by_name["enum_map"].message_type
    open_entry = message_factory.GetMessageClass(entry_descriptor)
    print(f"protobuf={protobuf.__version__} runtime=upb")
    for line in (ROOT / "reference/observed.txt").read_text().splitlines():
        name, *columns = line.split()
        run_case(name, dict(col.split("=", 1) for col in columns), closed, opened, open_entry)


if __name__ == "__main__":
    main()
