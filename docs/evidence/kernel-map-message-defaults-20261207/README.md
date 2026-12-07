# Message-valued map defaults in official Rust-generated bindings

A decoded key-only entry in a proto2 message-valued map now has its own arena-owned default child. A lookup can read the child's declared defaults. Separate entries receive distinct children. An explicit empty value still consumes a wire nesting level. A synthetic entry with unknown fields is forwarded in the parent's unknown data and does not displace a valid value for the same key.

The latest check matched Google Rust and C/upb on all 105 parse outcomes and typed lookups. The original capture below identifies the differences that motivated the later changes. [Required-field results](#required-field-checks-during-map-decoding) · [Encoder-depth results](../kernel-encode-depth-20261207/README.md)

## Original map-default capture

| Comparison with direct Google C/upb | Scalar-fix baseline | Message-map candidate |
| --- | ---: | ---: |
| Parse outcome and typed lookup on the original 33 message-map controls | 20/33 | 32/33 |
| Parse outcome and typed lookup on all cases | 81/105 | 102/105 |
| Typed outcome and encoded result on all cases | 66/105 | 91/105 |

The original 33 rows were rerun alongside 72 additional controls. The latter cover fragments merged within one entry, duplicate-key replacement, nested unknown fields, raw/partial and strict required checks, and nested messages at 97–100 enclosing levels. For shallow cases the encoded result is the complete wire bytes. For depth cases it is the encoded length or encoder failure. Google's official Rust and direct C peer agree on every row.

The three outstanding typed differences all involve an incomplete required message followed by a completing fragment or replacement. Pbrs maintains its existing final-tree initialization behavior. Google's pinned upb records a required error while parsing the earlier incomplete state and still reports it after the final value is complete. The candidate retains this distinction. In the partial parse mode both readers return the completed value.

At 99 enclosing layers both readers accept a missing child while rejecting an explicit empty child that would exceed the wire limit. Google then fails serialization of the materialized child; pbrs can emit that additional level, which Google's parser rejects when subsequently read. The two affected fixture rows are the optional child with strict parsing and the required child with partial parsing. These encoder-depth behavior differences are recorded in the output.

Several additional byte-level differences involve a discarded synthetic entry with both known and unknown tags. Pbrs can preserve its original payload byte order; Google may place its known tags first. All 67 successful candidate encodings were fed to Google C/upb. Sixty-two produced the same Google lookup and re-encoding as the original input. The remaining five are the three completed-value cases and the two depth-boundary cases described above. The `forwarded_to_c` column records the resulting C lookup and re-encoding, including the depth exceptions and normalization of earlier incomplete state.

## Required-field checks during map decoding

Against baseline `9934f8c`, the required-map candidate matches Google Rust and direct C/upb on parse status and typed lookup in all 105 rows (previously 102). Three formerly accepted strict parses now report a missing required field. One entry omits the value before another with the same key replaces it. A second case splits the value across an incomplete then complete fragment in one entry. A third replaces an explicit incomplete value with a complete entry. In each case the partial parser returns the completed value. The generated mutable API also checks the typed destination after a strict error, including a discarded entry with unknown fields followed by a valid entry. All 62 successful encodings produce the same Google lookup and re-encoding as their original input. Nine rows still differ in how known and unknown tags are ordered in a forwarded map entry.

The check covers direct required fields of message-valued map entries. The runtime retains its final-tree initialization behavior for ordinary singular submessages. Google records a missing required bit when a child frame closes, continues decoding, and reports the error after the top-level parse finishes. Its map decoder also checks an omitted default child. [Google map decoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/decode.c#L552-L568) · [Required-field status](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/internal/decoder.c#L20-L29).

Replay this later pair with the original fixture and its five explicit expectation updates:

```sh
./replay.py --required-map --baseline /path/to/9934f8c --candidate /path/to/required-map-fix --output /path/to/new-directory
```

## Reproduce

```sh
./replay.py --baseline /absolute/path/to/scalar-fix --candidate /absolute/path/to/message-fix --output /absolute/path/to/new-directory
```

Use source commit `4ef47ed` as the scalar-fix baseline, the incremental message-valued map change for the candidate, protoc 35.1, Cargo, Python 3.10 or newer, and a C compiler. The lock-pinned Google Rust crate version is `4.35.1-release`; Cargo's metadata and build-script output identify its matching C/upb archive. The run used Rust 1.100.0. The original generated Rust accessors and public parse/serialize methods are exercised against all three Rust runtime choices. For the direct C peer the fixture's generated descriptor strings, linked mini tables, map lookup, decoder, and encoder are used. The `wire` column holds the unwrapped map message and `layers` specifies how many generated Layer wrappers enclose it. The replay validates each outcome individually. These tests measure correctness only. [Google map decoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/decode.c) · [Google depth limits](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/internal/constants.h).
