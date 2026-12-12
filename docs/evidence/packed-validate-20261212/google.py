"""Compare the public Rust boundary test's bytes with the pinned C++ compiler."""
from subprocess import PIPE, check_output, run

SCHEMA = "tests/frontend_corpus/proto/protobuf"
MESSAGE = "protobuf_test_messages.proto3.TestAllTypesProto3"
PROTO = "google/protobuf/test_messages_proto3.proto"


def protoc(op, source):
    return run(["protoc", "-I", SCHEMA, f"--{op}={MESSAGE}", PROTO],
               input=source, stdout=PIPE, stderr=PIPE)


def frame(payload):
    return bytes([0xe2, 4, len(payload)]) + payload


if __name__ == "__main__":
    if check_output(["protoc", "--version"]).strip() != b"libprotoc 35.1":
        raise SystemExit("Use protoc 35.1 for this comparison.")
    data = bytearray(120)
    data[7:9] = bytes([128, 1])
    for start in [14, 24, 55, 110]:
        data[start:start + 10] = bytes([255] * 9 + [1])
    decoded = protoc("decode", frame(data))
    decoded.check_returncode()
    values = [int(line.split()[1]) for line in decoded.stdout.splitlines()]
    assert len(values) == 83 and [x for x in values if x] == [128, -1, -1, -1, -1]
    encoded = protoc("encode", decoded.stdout)
    encoded.check_returncode()
    assert encoded.stdout == frame(data)
    print("Valid 83-value run decoded and re-encoded identically.")
    for payload in [data[:-2], data[:-1], data[:-1] + bytes([128])]:
        rejected = protoc("decode", frame(payload) + bytes([8, 7]))
        assert rejected.returncode != 0 and b"Failed to parse input" in rejected.stderr
    print("Truncated values and a tenth continuation rejected.")
    for index, offset in enumerate([23, 33, 64, 119], 1):
        changed = data.copy()
        changed[offset] = 2
        overflow = protoc("decode", frame(changed))
        overflow.check_returncode()
        values = [int(line.split()[1]) for line in overflow.stdout.splitlines()]
        assert len(values) == 83 and [x for x in values if x][index] == 2**63 - 1
    print("Known difference at all four offsets. protoc accepts a final 2 and returns i64::MAX.")
