# Omitted scalar map values in official Rust-generated messages

The proto2 fixture generates one map per value type. The Rust consumers use the original protoc 35.1 bindings, read the result with the generated map accessor and serialize it. The independent C peer uses the actual generated mini descriptors, the pinned crate's unmodified C/upb library, its map lookup and its encoder. The schema, wire payloads and full observed results are included. Each row identifies the looked-up key, parse mode, lookup result and encoded bytes. `absent` means that lookup returned no value. `value=` means a present empty string or byte string.

A key-only `map<int32,int32>` entry such as `0a020807` denotes key 7 with zero value. Before the change, pbrs returned an absent lookup and emitted the input again. The candidate and both Google peers return zero and emit `0a0408071000`. When a synthetic scalar map entry contains an unknown field, preserving the entire entry as parent unknown data also keeps a prior legitimate value for the same key. Google C/upb implements the same typed-map rule. [Map encoding](https://protobuf.dev/programming-guides/encoding/#maps) · [Google C/upb decoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/decode.c).

| Scoped comparison | Stock | Candidate |
| --- | ---: | ---: |
| Scalar/enum parse and typed lookup agree with C/upb | 36/59 | 59/59 |
| Scalar/enum typed lookup and exact serialized bytes agree | 22/59 | 53/59 |
| Message-valued controls, parse and typed lookup | 20/33 | 20/33 |

In six scalar/enum rows, pbrs preserves the original ordering inside the unknown map-entry payload and Google emits recognized fields before unknown fields. Across all 54 successful scalar/enum rows, a C decoder consuming the candidate's serialized bytes produced the original Google lookup and C re-encoding. Five malformed scalar rows were rejected. Both Google peers agreed on every lookup and encoded byte sequence across all 92 rows.

A legal closed-enum map defaults to zero. The fixture includes recognized ONE, unrecognized 42, a recognized occurrence after 42 within one entry, wrong-wire tags, and both duplicate entry orders. Pinned protoc rejects the separate `nonzero.proto` control because a map enum must declare zero as its first value, even when a later declaration is zero.

Ordinary message-valued map defaults remain open. With an omitted Child value, Google returns a present child whose accessor yields its declared default 71. Pbrs returns an absent lookup. The control also covers a child with a required field under both parse modes. These message-valued rows measure the existing boundary.

## Replay

```sh
./replay.py --baseline /absolute/path/to/stock --candidate /absolute/path/to/patched --output /absolute/path/to/new-directory
```

Use stock `6a02108ebf9ce3220cdd173ca0d4320b33dde681`, the candidate relative to that source, protoc 35.1, Cargo, Python 3.10 or newer, and a C compiler. Google Rust and C both come from crates.io `protobuf = 4.35.1-release`. The script reads Cargo's package metadata and build-script output to select that C archive. This run used Rust 1.100.0 on Linux. Each unique field/case/mode must reproduce its recorded output on all four paths. The replay additionally feeds each successful candidate scalar encoding to C and requires Google's original typed value and re-encoding. The runtime suite exercises 15 omitted scalar shapes against explicitly encoded zeros. No timing was performed.

## Remaining mixed UTF-8 representation constraint

Official protoc emits `$1TE` for a verified singular string followed by an unchecked repeated string, and `$1ET` when the policies are reversed. Both decode into the same public MiniTable representation in pbrs: identical field numbers, declared string types, cardinalities, sub-pointers, presence, packing, and oneof data, with a false table-wide UTF-8 flag. The Google peer accepts different fields for the two tables. The sole per-message hook in generated code, `AssociatedMiniTable::mini_table()`, stores the result of `build_mini_table(descriptor)` in a OnceLock and returns a one-pointer handle. `MsgData.mt` and the linked nested/map fields carry only such handles. The generated file's `__unstable::DescriptorInfo` is a separate constant. The generated message and parsing traits provide no accessor for that constant or its message descriptor path. A parse-time lookup through those existing interfaces therefore cannot distinguish the two policies. Retaining the field flags requires an explicit metadata carrier in the kernel contract or support in the original generator. [Pinned UTF-8 policy rows](https://github.com/mingley/pure-protobuf/blob/6a02108ebf9ce3220cdd173ca0d4320b33dde681/docs/evidence/kernel-utf8-20261207/policy/results.csv) · [Kernel message trait](https://github.com/mingley/pure-protobuf/blob/6a02108ebf9ce3220cdd173ca0d4320b33dde681/src/runtime/reflect.rs).
