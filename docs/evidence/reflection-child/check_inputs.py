"""Run inside the prepared scratch directory with Google protobuf 7.35.1."""
from pathlib import Path
from subprocess import check_output

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

assert protobuf.__version__ == "7.35.1" and Type() in ("upb", "python")
assert check_output(["protoc", "--version"]).strip() == b"libprotoc 35.1"
here = Path(__file__).resolve().parent
pool = descriptor_pool.DescriptorPool()


def load(path, name):
    schema, = descriptor_pb2.FileDescriptorSet.FromString(Path(path).read_bytes()).file
    pool.Add(schema)
    return message_factory.GetMessageClass(pool.FindMessageTypeByName(name))


def check_set():
    proto = ["protoc", "child.proto"]
    check_output([*proto, "--descriptor_set_out=" + str(Path("child.fds").resolve())], cwd=here)
    parent = load("child.fds", "nested.Parent")
    # The extension type is outside the parent field graph. Register its class too.
    payload = pool.FindExtensionByName("nested.payload")
    message_factory.GetMessageClass(payload.message_type)
    wire = bytes.fromhex("0a00 0a08 0b10641a02082a0c")
    text = b"items {} items { [nested.payload] { id: 42 } }"
    assert check_output([*proto, "--encode=nested.Parent"], cwd=here, input=text) == wire
    value = parent.FromString(wire)
    assert len(value.items) == 2 and value.items[0].ByteSize() == 0
    assert value.items[1].Extensions[payload].id == 42
    assert value.ByteSize() == len(wire)
    assert value.SerializeToString(deterministic=True) == wire
    print(Type(), "checked MessageSet size, value and wire")


def check_cases():
    message = load("cases.fds", "study.Samples")
    files = sorted(Path.cwd().glob("*.bin"))
    assert len(files) == 52
    for path in files:
        wire = path.read_bytes()
        value = message.FromString(wire)
        assert value.ByteSize() == len(wire), path
        assert value.SerializeToString(deterministic=True) == wire, path
        case = path.stem
        if case.startswith("payload-"):
            assert value.child.ByteSize() == int(case.split("-")[1])
        if case.startswith("depth-"):
            for _ in range(int(case.split("-")[1])):
                assert value.HasField("child")
                value = value.child
            assert value.code == 42 and not value.HasField("child")
        if case == "nested":
            assert len(wire) == 13 and value.code == 42
            assert list(value.child.ids) == [1, 2, 3]
            assert list(value.child.flags) == [False, True]
    print(Type(), "checked", len(files), "cases")


check_set()
check_cases()
