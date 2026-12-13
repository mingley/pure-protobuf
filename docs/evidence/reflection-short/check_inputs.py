"""Run from the measurement directory after build.sh, with Python protobuf 7.35.1."""
from pathlib import Path

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

assert protobuf.__version__ == "7.35.1" and Type() in ("python", "upb")
schema, = descriptor_pb2.FileDescriptorSet.FromString(Path("cases.fds").read_bytes()).file
pool = descriptor_pool.DescriptorPool()
pool.Add(schema)
message = message_factory.GetMessageClass(pool.FindMessageTypeByName("study.Samples"))
files = sorted(Path.cwd().glob("*.bin"))
assert len(files) == 39
for path in files:
    wire = path.read_bytes()
    value = message.FromString(wire)
    assert value.SerializeToString(deterministic=True) == wire, path
    case = path.stem
    if case.startswith(("words-", "double-", "several-")):
        kind, count = case.split("-")
        n = int(count)
        assert len(value.words) == (0 if kind == "double" else n)
        assert len(value.readings) == (0 if kind == "words" else n)
    if case.startswith("control-"):
        _, words, readings = case.split("-")
        assert (len(value.words), len(value.readings)) == (int(words), int(readings))
    if case.startswith(("control-", "several")):
        assert list(value.ids) == [0, -1, 2] and list(value.flags) == [True, False] and value.label == "ok"
print(Type(), "verified", len(files), "messages")
