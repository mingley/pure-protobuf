"""Recheck the Timestamp merge from tests/runtime.rs on a Google Python backend."""
from google.protobuf import __version__
from google.protobuf.internal.api_implementation import Type
from google.protobuf.message import DecodeError
from google.protobuf.timestamp_pb2 import Timestamp

if __version__ != "7.35.1" or Type() not in ("python", "upb"):
    raise SystemExit("select protobuf 7.35.1 with the python or upb backend")

update = bytes([8, 172, 2, 10, 2, 8, 7, 35, 16, 9, 36, 24, 2])
expected = bytes([8, 172, 2, 24, 1, 10, 2, 8, 7, 35, 16, 9, 36, 24, 2])
for tail in (b"", bytes([10, 2, 7]), bytes([29, 1, 2, 3]), bytes([35, 8, 7, 44])):
    msg = Timestamp.FromString(bytes([8, 1, 24, 1]))
    try:
        msg.MergeFromString(update + tail)
    except DecodeError:
        if not tail:
            raise
    else:
        if tail:
            raise ValueError("accepted an incomplete or mismatched field")
    if (msg.seconds, msg.nanos, msg.ByteSize(), msg.SerializeToString()) != (300, 0, len(expected), expected):
        raise ValueError("the complete prefix changed")
    msg.MergeFromString(bytes([24, 3]))
    if msg.SerializeToString() != expected + bytes([24, 3]):
        raise ValueError("lost unknown field order during recovery")
print(__version__, Type(), "one complete and three interrupted merges matched, including recovery")
