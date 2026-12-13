"""Check both schemas and the Rust fixtures with an independent protobuf backend."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from google.protobuf import __version__, descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

from check import CASES, HERE

if __version__ != "7.35.1" or Type() not in ("python", "upb"):
    raise SystemExit("select protobuf 7.35.1 with the python or upb backend")
if subprocess.check_output(["protoc", "--version"], text=True).strip() != "libprotoc 35.1":
    raise SystemExit("use protoc 35.1")
layout = json.loads(((Path(sys.argv[1]) if sys.argv[1:] else HERE) / "layout.json").read_text())
base = (HERE / "fields.proto").read_bytes()
renames = {"packed_fixed32": "series_fixed32", "repeated_nested_message": "readings_nested_message"}
trial = base
for old, new in renames.items():
    trial = trial.replace(old.encode(), new.encode())

for variant, source in (("base", base), ("trial", trial)):
    if layout["sources"][variant + ".proto"] != [len(source), sha256(source).hexdigest()]:
        raise ValueError(f"{variant} schema differs from the measured one")
    with tempfile.TemporaryDirectory() as cwd:
        path = Path(cwd)
        (path / "fields.proto").write_bytes(source)
        subprocess.run(["protoc", "--descriptor_set_out=set.pb", "fields.proto"], cwd=cwd, check=True)
        desc, = descriptor_pb2.FileDescriptorSet.FromString((path / "set.pb").read_bytes()).file
    pool = descriptor_pool.DescriptorPool()
    pool.AddSerializedFile(desc.SerializeToString())
    for case in CASES:
        row = layout["cases"][case]
        wire = bytes.fromhex(row["wire"])
        family = "Fixed" if "fixed" in case else "Nested"
        name = "cases." + family + {"0": "", "5": "Five", "6": "Six"}[case[-1]]
        schema = pool.FindMessageTypeByName(name)
        msg = message_factory.GetMessageClass(schema).FromString(wire)
        first = getattr(msg, schema.fields_by_number[1].name)
        actual = list(first) if family == "Fixed" else [x.id for x in first]
        other = list(getattr(msg, "a", ()))
        expected = [] if case.startswith("other") else list(range(1, 17))
        sibling = [3, 5, 7, 9] if case.startswith(("other", "both")) else []
        if (actual, other, sum(actual + other), msg.SerializeToString()) != (expected, sibling, row["sum"], wire):
            raise ValueError(f"{variant} {case}")
    if variant == "base":
        original = desc
    else:
        changed = 0
        for message in original.message_type:
            for field in message.field:
                if field.number == 1 and field.name in renames:
                    field.name = renames[field.name]
                    changed += 1
        if changed != 6 or desc != original:
            raise ValueError("unexpected descriptor change")
print(__version__, Type(), "only six field names differ,", len(CASES), "fixtures agree on both schemas")
