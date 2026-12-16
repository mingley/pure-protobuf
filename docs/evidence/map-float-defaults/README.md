# Encoding negative zero in map values

When the sign of zero matters, use `value.to_bits() == 0` to identify
positive zero. Floating-point equality also matches negative zero.

The [consumer](main.rs) uses fields 66 and 67 from
[TestAllTypesProto3](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/test_messages_proto3.proto#L165-L166).
Each map has one entry at integer key 1. The native Rust bindings at
[`e2a5444`](https://github.com/mingley/pure-protobuf/commit/e2a54441734c704558cf326cd1c3cc6a9aedaf24)
wrote both entries. Both pbrs and Prost decoded the original bits exactly.
The difference appeared when Prost wrote the entries again.

| Input values · float and double | pbrs bytes | Prost bytes | After reading Prost output |
| --- | ---: | ---: | --- |
| Positive zero | 24 | 10 | Both positive |
| Negative zero | 24 | 10 | Both positive |
| NaNs with payloads `7fc01234` and `7ff8123456789abc` | 24 | 24 | Both payloads preserved |

These are total message sizes for two maps. Prost 0.14.4 and 0.14.6
with `BTreeMap` produced the same bytes. Both omitted the value fields
for either zero, retaining both keys. Here is the negative-zero case
in hex, with one line per entry.

| Field | pbrs | Prost |
| --- | --- | --- |
| 66 · float | `92040708011500000080` | `9204020801` |
| 67 · double | `9a040b0801110000000000000080` | `9a04020801` |

Google protoc 35.1 decoded and re-encoded both zero cases through
text format. It reproduced the original pbrs bytes. For either Prost
input it emitted the pbrs **positive-zero** bytes. The NaN check uses
binary APIs only, since text conversion can discard payload bits.

## Reproduce

Run `bash docs/evidence/map-float-defaults/replay.sh` from the repository
root with the pinned protobuf checkout, protoc 35.1, Rust 1.100.0 and
cached Cargo dependencies for both Prost versions. The [script](replay.sh)
builds outside the checkout and prints the directory with the original
bytes, peer bytes and protoc results. It checks predicted sizes, both
readers' bit patterns, the two independent protoc round trips per sign
and agreement between Prost releases.

This is a compatibility check for the [open map decision](../../decisions/map-entry-wire-parity.md).
The original RPC fixtures exercise integer defaults. Their four-byte
difference is independent of this example.
