"""Check the same eight protoc wires with a second official implementation."""
from pathlib import Path
import sys

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal import api_implementation

assert (protobuf.__version__, api_implementation.Type()) == ("7.35.1", "upb")
folder = Path(sys.argv[1])
pool = descriptor_pool.DescriptorPool()
for file in descriptor_pb2.FileDescriptorSet.FromString((folder / "cases.fds").read_bytes()).file:
    pool.Add(file)
Samples = message_factory.GetMessageClass(pool.FindMessageTypeByName("study.Samples"))
for kind, field in [("fixed32", "words"), ("double", "readings")]:
    for n in (1, 16, 32, 256):
        wire = (folder / f"{kind}-{n}.bin").read_bytes()
        message = Samples.FromString(wire)
        assert len(getattr(message, field)) == n
        assert message.SerializeToString(deterministic=True) == wire
        print(kind, n, len(wire))
