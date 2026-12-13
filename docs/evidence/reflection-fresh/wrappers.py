"""Check the C++ encoder's wrapper lengths with each Google Python runtime."""
from pathlib import Path
from subprocess import check_output

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

assert protobuf.__version__ == "7.35.1" and Type() in ("upb", "python")
here = Path(__file__).resolve().parent
proto = ["protoc", "wrappers.proto"]
check_output([*proto, "--descriptor_set_out=" + str(Path("wrappers.fds").resolve())], cwd=here)
schema, = descriptor_pb2.FileDescriptorSet.FromString(Path("wrappers.fds").read_bytes()).file
pool = descriptor_pool.DescriptorPool()
pool.Add(schema)
message = message_factory.GetMessageClass(pool.FindMessageTypeByName("fresh.Envelope"))
# A two-byte tag plus a one- or two-byte data length.
for size in (0, 124, 16379):
    body = (b'blob {data: "' + b'\\377' * size + b'"} label {data: "' + b'x' * (size + 1)
            + b'"} counter {count: 0}')
    wire = check_output([*proto, "--encode=fresh.Envelope"], input=body, cwd=here)
    value = message.FromString(wire)
    assert value.blob.HasField("data") and value.blob.data == b'\xff' * size
    assert value.label.data == 'x' * (size + 1)
    assert value.HasField("counter") and value.counter.ByteSize() == 0
    assert value.blob.ByteSize() == size + (3 if size < 128 else 4)
    assert value.label.ByteSize() == value.blob.ByteSize() + 1
    assert value.SerializeToString(deterministic=True) == wire
    Path(f"siblings-{size}.wire").write_bytes(wire)
    print(Type(), value.blob.ByteSize(), value.label.ByteSize(), len(wire))
