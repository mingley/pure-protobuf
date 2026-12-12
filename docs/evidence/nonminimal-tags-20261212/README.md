# Which protobuf tags do the Rust and Google parsers accept?

> **Historical snapshot.** PK-04j changed tag acceptance in `28f0cbf`.
> Use the [current comparison](../bounded-tags-20261212/README.md#compare-against-google-and-prost)
> on newer checkouts. The results below describe the earlier strict parser.

**PK-04i · December 12, 2026 · compatibility decision.** Target the
behavior of generated C++ and direct upb C for field tags. Both accept
the tested complete tags with redundant bytes **up to five bytes total**.
Both reject the six-byte example. pbrs at [`cfe56fe`](https://github.com/mingley/pure-protobuf/commit/cfe56feb75f86fc5a48dd3ae02b8171bc2ce5588)
requires the shortest tag encoding. **No decoder change ships here.**
PK-04j covers the change and its compatibility checks.

For example, field 1 can carry the integer 7 as `08 07`. Replacing the
tag `08` with `88 00` gives the same field number and wire type. All four
pbrs paths reject the longer tag. Replacing the **value** instead, as in
`08 87 00`, succeeds. When sending to existing pbrs consumers, use the
shortest tag encoding. A normal generated writer already does this.

[See all 33 inputs and output bytes](results.tsv) ·
[Run the comparison](#run-the-comparison) ·
[Review the implementation plan](#what-to-change)

## Results

The [comparison](compare.py) exercises the [ten original inputs](../../../tests/proof/codec_benchmark/tests/repeated_wire.tsv)
and 23 more cases. It checks the exact bytes emitted by each parser after
a successful parse. In the table, accept means the parser returned a
message. An implementation may discard unknown fields.

| Inputs | Count | pbrs, all four paths | Prost 0.14.4 | C++ 35.1 | upb 35.1 |
| --- | ---: | --- | --- | --- | --- |
| Shortest tags, including longer encodings of values | 13 | Accept | Accept | Accept | Accept |
| Non-minimal tags spanning 2 to 5 bytes | 11 | Reject | Accept | Accept | Accept |
| Field 1 encoded in 6 tag bytes | 1 | Reject | Accept | Reject | Reject |
| Truncated tags or values, or field zero | 8 | Reject | Reject | Reject | Reject |

The [schema](tags.proto) has two packed lists, field 1 and field 76.
Field 92 is unknown. Field 101 is a declared `int32` extension. The
[generated Rust and dynamic comparisons](compare.rs) use the same
Edition 2024 schema as [generated C++](cpp.cc) and [direct upb](upb.c).
The four pbrs columns cover default generation, typed extension
selection, a standalone dynamic descriptor and a pooled dynamic descriptor.
Their parse outcomes and serialized bytes agreed on every input.

Prost uses a derived message with the two equivalent packed proto2
fields. Its 0.14.4 generator does not accept Edition 2024 syntax.
Field 101 is unknown in this comparison. The Prost column measures only
wire handling for that field. The typed pbrs, pooled dynamic, C++ and
upb consumers each assert that accepted extension inputs expose 7.
The upb consumer registers the extension before decoding.

### Why compare the output too?

- With extension bytes `a8 06 87 00`, the pbrs paths, C++ and upb emit
  `a8 06 07`. The Prost comparison emits an empty message.
- With unknown field bytes `e0 05 87 00`, pbrs and C++ emit
  `e0 05 07`. upb retains the original bytes. Prost drops the field.
- A longer unknown tag, `e0 85 00 07`, fails in pbrs. C++ rewrites the
  tag and upb retains it. For this input, decoding compatibility and
  byte-for-byte forwarding are separate questions.

`err` in [results.tsv](results.tsv) means parse failure. `empty` means
successful parsing followed by zero serialized bytes. All other cells
are hex bytes. These observations apply to this corpus and version set.
They leave fifth-byte overflow, invalid wire types and full Edition 2024
conformance unverified. This comparison measures compatibility only.

## What to change

1. In [`decode_tag`](../../../src/wire.rs), keep the one-byte path.
   For longer keys, allow redundant varint groups within the five-byte
   limit. Preserve field-number, wire, overflow, group and truncation
   checks. Changing the minimality check alone would also admit the
   six-byte example. Keep value varints independent.
2. Verify ordinary, unknown, dynamic and extension parsing. A producer
   using a longer tag could now deliver a value to an application where
   parsing previously failed. Document that input change. Review the
   [typed extension consumer](../../../tests/fixtures/edition2024/typed_int32_consumer.rs),
   [repeated-tag consumer](../../../tests/proof/repeated_tag/src/main.rs),
   the independent reference decoder, and the strict rows in
   [the Rust comparison](../../../tests/proof/codec_benchmark/tests/repeated_wire.rs).
   Preserve this snapshot as evidence for the old revision.
3. Check cursor and partial-state behavior at every truncated boundary.
   Keep newly encoded tags minimal and the existing unknown-field output
   policy. Rerun native conformance, generated consumers, the differential
   decoder campaign and packed and unpacked performance controls before
   landing a change.

## Run the comparison

On Linux, use Python 3.10+, Bash, pkg-config, C11, C++17 and a protobuf
35.1 prefix with `protoc`, `protoc-gen-upb`, `protoc-gen-upb_minitable`,
headers, `lib/libupb.a`, utf8_range and `lib/pkgconfig/protobuf.pc`.
The probe used GCC 14.2, Python 3.12 and Rust 1.100.0 and 1.85.0.
Set `PROTOBUF_PREFIX` to the absolute installation directory. Run
from the repository root. For a historical replay, use the core sources
and original ten-row fixture at `cfe56fe` and copy this directory to
`docs/evidence/nonminimal-tags-20261212` in that checkout.

```sh
cd docs/evidence/nonminimal-tags-20261212
export PATH="$PROTOBUF_PREFIX/bin:$PATH"
export PROTOC="$PROTOBUF_PREFIX/bin/protoc"
export LD_LIBRARY_PATH="$PROTOBUF_PREFIX/lib:${LD_LIBRARY_PATH:-}"
work=$(mktemp -d)
bash build_peers.sh "$work/peers"
python3 -B compare.py "$work/peers"
```

The script runs the locked Rust consumer, compares all 231 result
cells and prints a diff on any mismatch. It uses a temporary native
build. The shipping crates and hosted CI have no new dependencies.
