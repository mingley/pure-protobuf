"""Build sibling fixtures with C++ protoc and check each Google Python backend."""
from pathlib import Path
from subprocess import check_output

from google import protobuf
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.internal.api_implementation import Type

assert protobuf.__version__ == "7.35.1" and Type() in ("upb", "python")
here = Path(__file__).resolve().parent
proto = ["protoc", "packed.proto"]
fds = Path("packed.fds").resolve()
check_output([*proto, "--descriptor_set_out=" + str(fds)], cwd=here)
schema, = descriptor_pb2.FileDescriptorSet.FromString(fds.read_bytes()).file
pool = descriptor_pool.DescriptorPool()
pool.Add(schema)
message = message_factory.GetMessageClass(pool.FindMessageTypeByName("packed.Envelope"))


def check(name, left, right):
    body = f"first {{ {left} }} second {{ {right} }} empty {{}}"
    wire = check_output([*proto, "--encode=packed.Envelope"], input=body.encode(), cwd=here)
    value = message.FromString(wire)
    assert all(value.HasField(field) for field in ("first", "second", "empty"))
    assert value.empty.ByteSize() == 0 and value.ByteSize() == len(wire)
    assert value.SerializeToString(deterministic=True) == wire
    Path(f"packed-{name}.wire").write_bytes(wire)
    return value


# Two-byte tags. Cross either the outer length prefix or the inner one.
for size, lengths in [(124, (127, 128)), (127, (130, 132)),
                      (16379, (16383, 16384)), (16383, (16387, 16389))]:
    value = check(size, "ids: [0" + ",1" * (size - 1) + "]", "ids: [2" + ",3" * size + "]")
    assert (value.first.ByteSize(), value.second.ByteSize()) == lengths

pairs = [
    ("ids: [0, 127, 128, 4294967295]", "counts: [0, 16384, 18446744073709551615]"),
    ("numbers: [-2147483648, 1]", "totals: [-9223372036854775808, 0]"),
    ("differences: [-64, 64, 0]", "offsets: [-9223372036854775808, -1, 33]"),
    ("words: [" + ",".join(map(str, range(256))) + "]", "longs: [3, 18446744073709551615]"),
    ("signed_words: [-1, 2147483647]", "signed_longs: [-2, 9223372036854775807]"),
    ("ratios: [-0.0, 1.5]", "readings: [1, 2, 3, 4, 5, 6, 7, -0.0, -0.125]"),
    ("flags: [true, false]", "colors: [BLUE, RED, GREEN]"),
]
for i, (left, right) in enumerate(pairs):
    value = check(i, left, right)
    assert value.first.ByteSize() > 0 and value.second.ByteSize() > 0
print(Type(), "matched 14 packed types and both prefix boundaries")
