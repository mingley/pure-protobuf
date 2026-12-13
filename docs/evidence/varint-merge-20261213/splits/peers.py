"""Observe the same field through Google's Python Int64Value (int64 field 1)."""
from collections import Counter
from hashlib import sha256

from google.protobuf import __version__
from google.protobuf.internal.api_implementation import Type
from google.protobuf.message import DecodeError
from google.protobuf.wrappers_pb2 import Int64Value

if __version__ != "7.35.1" or Type() not in ("python", "upb"):
    raise SystemExit("use Python protobuf 7.35.1 with the python or upb backend")

# Recreate widths.rs with Google encoding and compare its digest to build.sh.
order = list(range(1, 11)) * 8
seed = 193
for i in range(79, 0, -1):
    seed = (seed * 1664525 + 1013904223) & 0xffffffff
    j = seed % (i + 1)
    order[i], order[j] = order[j], order[i]
fields = []
for n in order:
    value = {4: 123456789, 10: -1}.get(n, (1 << (7 * (n - 1))) | 3)
    fields.append(Int64Value(value=value).SerializeToString())
wire = b"".join(fields)
if sha256(wire).hexdigest() != "73ee3836108c27d8a33a633f90454e6338d84c864ec6d97f9a1525362fc44026":
    raise ValueError("unexpected input")

ends = [0]
for field in fields:
    ends.append(ends[-1] + len(field))


def merge(dst, data, last):
    if dst.MergeFromString(data) != len(data) or dst.SerializeToString() != last:
        raise ValueError("wrong final value or consumed length")


complete = 0
states = Counter()
labels = {(True, True): "both", (True, False): "prior", (False, True): "prefix"}
for group in (1, 2, 4, 8, 16, 80):
    msg = Int64Value(value=5)
    for start in range(0, 80, group):
        end = start + group
        last = fields[end - 1]
        prior = fields[end - 2] if end > 1 else bytes([8, 5])
        for cut in range(ends[end - 1] + 1, ends[end]):
            trial = Int64Value()
            trial.CopyFrom(msg)
            try:
                trial.MergeFromString(wire[ends[start]:cut])
            except DecodeError:
                # Observe state, without assuming any cross-SDK guarantee on failure.
                payload = wire[ends[end - 1] + 1:cut]
                prefix = sum((b & 127) << (7 * i) for i, b in enumerate(payload))
                matches = trial.SerializeToString() == prior, trial.value == prefix
                states[labels.get(matches, "other")] += 1
            else:
                raise ValueError("accepted a truncated field")
            merge(trial, last, last)
        merge(msg, wire[ends[start]:ends[end]], last)
        complete += 1
if (complete, sum(states.values())) != (156, 860):
    raise ValueError("missing split cases")
print(__version__, Type(), complete, "complete, 860 truncated and recovered, post-error", dict(states))
