"""Verify the measured bytes and unknown-field round trip with both Google backends."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile

from google.protobuf import __version__, descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

from probe import HERE, check

if __version__ != "7.35.1" or Type() not in ("upb", "python"):
    raise SystemExit("select the python or upb backend of protobuf 7.35.1")
if subprocess.check_output(["protoc", "--version"], text=True).strip() != "libprotoc 35.1":
    raise SystemExit("use protoc 35.1")

root = HERE.parents[3]
layout = json.loads((HERE / "layout.json").read_text())
fixture = (HERE.parent / "fields.proto").read_text()
children = fixture[fixture.index("message Nested"):]
source = (fixture + children.replace("message Nested", "message Readings")
          .replace("repeated_nested_message", "readings_nested_message")).encode()
if any(layout["sources"][b + ".proto"] != [len(source), sha256(source).hexdigest()]
       for b in ("base", "trial")):
    raise ValueError("schema differs from capture")
pool = descriptor_pool.DescriptorPool()
with tempfile.TemporaryDirectory() as tmp:
    path = Path(tmp)
    (path / "codec_cases.proto").write_bytes(source)
    subprocess.run(["protoc", "-I.", "-I" + str(root / "rpc-bench/proto"), "-I" + str(root / "proto"),
                    "--include_imports", "--descriptor_set_out=set.pb", "codec_cases.proto",
                    "grpc/testing/control.proto"], cwd=tmp, check=True)
    for file in descriptor_pb2.FileDescriptorSet.FromString((path / "set.pb").read_bytes()).file:
        pool.AddSerializedFile(file.SerializeToString())

for case in check.CASES:
    row = layout["cases"][case]
    wire = bytes.fromhex(row["wire"])
    if "named" in case:
        family = "Nested" if case.startswith("named") else "Readings"
        name = "cases." + family + {"0": "", "5": "Five", "6": "Six"}[case[-1]]
    else:
        name = "grpc.testing.ScenarioResult"
    cls = message_factory.GetMessageClass(pool.FindMessageTypeByName(name))
    for suffix in (b"", bytes.fromhex("a0067b")):
        msg = cls.FromString(wire + suffix)
        if "named" in case:
            values = [v.id for v in getattr(msg, cls.DESCRIPTOR.fields_by_number[1].name)]
            other = list(getattr(msg, "a", ()))
            first = [] if case.startswith("other") else list(range(1, 17))
            second = [3, 5, 7, 9] if case.startswith(("other", "both")) else []
        else:
            values = [v.time_elapsed for v in msg.client_stats]
            other = [v.time_elapsed for v in msg.server_stats]
            first = [3] if case in ("client1", "workers2") else []
            second = [7] if case in ("server1", "workers2") else []
        if ((values, other) != (first, second) or sum(values + other) != row["sum"]
                or msg.SerializeToString() != wire + suffix):
            raise ValueError((case, suffix))
print(__version__, Type(), len(check.CASES), "ordered reads matched with and without unknowns")
