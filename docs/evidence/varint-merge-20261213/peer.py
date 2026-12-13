"""Compare scalar merge results, including every possible tenth byte."""
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys

from google.protobuf import __version__, descriptor_pb2, descriptor_pool, message, message_factory
from google.protobuf.internal import api_implementation


def inputs():
    for prefix in (b"", b"\x08\xac\x02"):  # also merge after a complete 300
        start = prefix + b"\x08"
        for width in range(1, 11):
            padded = start + b"\x80" * (width - 1)
            yield "canonical", padded + b"\x01", 1 << (7 * (width - 1)) if width < 10 else -(1 << 63)
            yield "zero", padded + b"\x00", 0
            yield "truncated", padded, None
        for last in range(256):
            result = -1 if last == 1 else (1 << 63) - 1 if last == 0 else None
            kind = "overflow" if 2 <= last < 128 else "terminal" if last < 2 else "unterminated"
            yield kind, start + b"\xff" * 9 + bytes([last]), result


def main():
    compiler = subprocess.check_output(["protoc", "--version"], text=True).strip()
    if (compiler, __version__, api_implementation.Type()) != ("libprotoc 35.1", "7.35.1", "upb"):
        raise RuntimeError("use protoc 35.1 and Python protobuf 7.35.1 with upb")
    subprocess.run(["protoc", "-Iproto", "--descriptor_set_out=cases.fds",
                    "proto/codec_cases.proto"], check=True)
    fds = descriptor_pb2.FileDescriptorSet.FromString(Path("cases.fds").read_bytes())
    descriptor = descriptor_pool.DescriptorPool().Add(fds.file[0])
    cls = message_factory.GetMessageClass(descriptor.message_types_by_name["Id"])
    cases = list(inputs())
    data = b"".join(bytes([len(wire)]) + wire for _, wire, _ in cases)
    results = subprocess.check_output([sys.argv[1]], input=data).splitlines()
    counts = Counter()
    for raw, (kind, wire, expected) in zip(results, cases, strict=True):
        native, prost = json.loads(raw)
        obj = cls(id=42)
        try:
            obj.MergeFromString(wire)
            upb = obj.id
        except message.DecodeError:
            upb = None
        google = expected
        if kind == "overflow":
            google = -1 if wire[-1] & 1 else (1 << 63) - 1
        if (native, prost, upb) != (expected, expected, google):
            raise ValueError((kind, wire.hex(), native, prost, upb))
        counts[kind] += 1
    print(compiler, "python upb", __version__, len(results), "cases", dict(counts))


if __name__ == "__main__":
    main()
