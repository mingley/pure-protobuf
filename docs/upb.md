# Relative to upb

Generate native Rust bindings with [`pbrs::codegen`](guides/codegen.md).
You can also link Google's generated Rust bindings against the experimental
pbrs kernel. Both paths expose Rust types. Neither implements the upb C ABI.

The comparison below uses the repository's pinned protobuf 4.x/upb baseline.
See [compatibility status](codegen-compatibility.md) for tested shared
consumers and [the UK plan](decisions/upb-kernel.md) for the proposed
kernel replacement.

Google calls the implementation beneath its generated Rust API a *kernel*.
Its design guide lists C++ full, C++ Lite and C upb. The official Cargo peer
used here is `protobuf 4.35.1-release`, backed by C upb. To exercise this
project's experimental pure-Rust kernel, build the same Google-generated
message against `pbrs`. To use the native bindings, generate messages with
`protoc-gen-pbrs`. Each path has a separate conformance result below.
[Google's kernel design](https://protobuf.dev/reference/rust/rust-design-decisions/) ·
[Google-generated Person consumer](../rust_out_person/tests/roundtrip.rs)

`pbrs` implements the application traits of that Rust API: `Parse`,
`Serialize`, `Clear`, `proto!`, `ProtoStr`, `RepeatedView`, and
`DynamicMessage`. Its storage and generated code differ from upb.

## Prepare Google-generated bindings

Use `pbrs` with its `codegen` feature as a build dependency. After
`protoc --rust_out` succeeds, run this step in `build.rs` on a dedicated
output directory. Use the same directory when including `generated.rs`.

```rust
pbrs::codegen::prepare_rust_out(&out_dir)?;
```

This is a **source compatibility change** for the experimental kernel.
The step shortens the lifetimes of two mutable reborrows and uses an
ownership transfer when a mutable proxy becomes a read view. Protoc 35
and 36 otherwise allow a hidden helper to outlive its receiver borrow.
An unprepared proxy fails to compile. Keep checked-in files pristine by
[preparing copies under `OUT_DIR`](../rust_out_person/build.rs).
Native bindings and Google's own runtime need no changes.

## Same job, different object

| Area | pbrs | crates.io protobuf 4.x |
|---|---|---|
| Object | Field-wise Rust struct. | `OwnedMessageInner { ptr, arena }`. |
| Parse | Generated `merge_inner`. | FFI `upb_Decode` + minitable. |
| Serialize | `write_to` into `Vec<u8>`. | New Arena, FFI `upb_Encode`, then `slice.to_vec()`. |
| Accessors | Struct fields and lazy slots. | FFI into the arena object. |
| Codegen | `protoc-gen-pbrs`. | `protoc --rust_out kernel=upb`. |
| Link of Google rust_out | MiniTable stand-in (`src/runtime.rs`); `rust_out_person`. | yes (upb C). |

v4 encode looks slow on small messages because every `serialize` allocates an
encode arena, calls into C, and copies the result into a Rust `Vec`. upb C is
not the bottleneck there. See `third_party/protobuf/rust/upb/wire.rs` after
running `./scripts/fetch-protobuf.sh`.

Historical contiguous-buffer benchmarks found that this overhead shrank on
large payloads, with a loss for pbrs on 5 MiB packed-fixed encoding. Those
results do not describe the newer shared-buffer native transport path. See
[benchmark evidence](benchmarks.md) and [large-payload copies](zero-copy.md)
for the different workloads and measurement limits.

<a id="tests-we-share-with-rust_upb"></a>

## Protobuf conformance by Rust backend

Run `bash scripts/conformance.sh` for native bindings. Run
`bash scripts/conformance.sh --testee rust-out` for Google-generated
bindings. The [paired check at `941864b`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/README.md#conformance)
used the official v35.1 runner through Edition 2023.

| Public consumer | Result | Coverage |
| --- | --- | --- |
| [Native bindings](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/native.json) from `protoc-gen-pbrs` | **Passed** both required runs and the recommended run. | Each passed 5,631 binary/JSON and 909 text cases. |
| [Google's unmodified `conformance_rust.rs`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/rust-out.json) with generated types linked to the pure-Rust kernel | **Fails the repository gate** (exit 1). The upstream runner accepted both required runs. Enforcing recommendations failed on a string extension. | Each required run had 2,834 successes, 2,796 binary/JSON skips and 909 text skips. All 6,540 named response categories matched Google Rust/C upb, including skips. |

Extension 133 reproduces the recommendation with four bytes, `aa 08 01 ff`.
The official C decoder rejects the invalid UTF-8 when given the extension's
descriptor. Without the registry it retains the same unknown bytes as the
two Rust test programs. [Eight registry and wire controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-google-conformance-20261207/controls.csv)

The separate [shared Rust behavior tests](../tests/google_shared.rs) exercise
plugin-generated types. Their 38 Cargo tests cover caller-visible operations.

## Gaps vs the upb kernel and vs Google rust_out

| Gap | Instead | Consequence |
|---|---|---|
| Google `protoc --rust_out` | `protoc-gen-pbrs`, or `pbrs::codegen::compile_protos` | Official rust_out 4.35.1-release of `person.proto` links as `protobuf` through `src/runtime.rs` (`rust_out_person`). Plugin gencode is the application path. |
| JSON / text specialized in upb/C++ | Field-wise JSON and text for Person-shaped proto3, extra proto3 scalars (bool / int64 / uint32 / uint64 / sint / fixed / sfixed / float / double / bytes / open enums, including repeated and scalar maps), real oneofs of that set (`OneofHole`), and `google.protobuf.Timestamp` / `Duration` / `Empty` / proto3 wrappers (official proto3 JSON: strings / `{}` / wrapped value). Map-of-enum is skipped because map-entry descriptors lack enum names at codegen. TAT and the other WKT (Struct, Value, ListValue, Any, FieldMask) still serialize, then `DynamicMessage`. | Correct for conformance. Not a JSON/text microbench winner. TAT is not closed. |
| Edition 2024 | Plugin max is 2024 for a qualified subset; repeated/map closed enums are rejected and typed extension accessors remain CG-14b. | Descriptor support, plugin generation, and official rust_out runtime support are separate qualifications; see the [edition contract](edition-2024.md). |
| C++-only string types | Ordinary strings. | `ctype=STRING_PIECE` / `CORD` and `pb.cpp.string_type=VIEW` are stored as ordinary strings. |
| `protobuf_gtest_matchers` | Skip `gtest_matchers_test.rs`. | Not implemented. |
| `__internal == ()` | `__internal` is a module (`SealedInternal`). | Deliberate: generated code needs `SealedInternal`. `no_internal_access_test.rs` does not apply. |
| `proto!` `#[cfg(bzl)]` `::crate::Type` | Skipped. | Bazel-qualified `proto!` paths are not supported. |
| Map representation | Last-wins pairs; maps with at least 16 entries can build a sorted index for reads. upb uses a hash table. | Measure parse, first access, and repeated lookup separately. Official rust_out raw maps use a different representation. |
| Arena lifetime | Plugin messages own their Rust allocations; `parse_bytes` can retain shared `Bytes`. | Sharing a buffer is supported, but caller-managed arena lifetimes and independent borrowed message roots are not the plugin API. |
| cpp kernel, lite runtime | None. | Not offered. |
| `no_std` | `default-features = false` with `alloc-only` (`Config::alloc_only(true)`). | Supported on `target_os = "none"` with pointer and 32-bit CAS atomics; reflection, JSON/text, transports, and `rust_out` remain `std`-only. See the [alloc-only guide](guides/alloc-only.md). |
| Cargo swap for `protobuf` 4.x | Different package name, gencode, and `__internal`. | Application traits match. Rebuild. |
| Fuzzing | In-tree `fuzz/` targets exercise wire data, descriptors, formats, varints, and gRPC frames. | A checked corpus and smoke test are not a sustained campaign; see the [recorded fuzz run](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/fuzz-2026-09-28.md). |
| 2 GiB cap | `MAX_MESSAGE_BYTES = 2^31 - 1`. | Same order as C++. |
| Nested `field.message` on a raw FileDescriptorSet skeleton | Look up by `type_name` in the pool. | Pointers on the skeleton are empty. |

### Views

Google Rust `MessageView` on upb can borrow the arena object. buffa
`decode_view` walks tags and returns field slices into the input buffer.

Our `FooView` borrows a parsed owned message. Lazy fields can share wire
storage, including a caller-supplied `Bytes` buffer, but there is no generated
wire-view root API yet. That design is tracked in the
[borrowed-view proposal](decisions/borrowed-views.md).

### Copying an absent child

In Google's generated Rust API, reading an absent child returns a default
view. Copying it into an owned message clears the previous contents.
Subsequent writes must serialize with the destination's field numbers.
For example, after `address.copy_from(Person::new().address())`,
`address.set_city("y")` encodes as `0a 01 79`. Copying the child with
`to_owned()` has the same wire behavior. The `dc94741` experimental
kernel lost the field on serialization in both cases. The corrected kernel
matches the official Rust/upb 4.35.1-release peer.
[Generated consumer and wire assertions](../rust_out_person/tests/roundtrip.rs) ·
[Eight controls against Google Rust/upb and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-default-view-copy-20261207/README.md)

### Field presence with Google's generated Rust bindings

When a proto3 field uses implicit presence, merging a source object with
`id = 0` into a destination with `id = 7` keeps the destination's 7.
Merging wire bytes that explicitly contain field 1 with value 0 sets the
destination to 0. An `optional` field set to its default keeps explicit
presence. The experimental Rust kernel on main now preserves all three
behaviors. The fix follows the `0.2.4` candidate at `9b3b337`.
[Field-presence specification](https://protobuf.dev/programming-guides/field_presence/) ·
[Generated Rust regression](../rust_out_person/tests/implicit_presence.rs)

The regression checks prepared Rust bindings from protoc 35.1, including
unknown fields, map, repeated and oneof defaults, and negative zero.
The same fixture passed with the official upb-backed Python packages
`protobuf 7.35.1` and `7.36.1`. The broader pinned suite passed 248 tests
in 19 original upstream suites and one local regression suite.
[Upstream suite scope and exclusions](codegen-compatibility.md)

To run the focused checks, use Python with the indicated `protobuf` wheel
installed and protoc 35.1. Run these commands from the repository root.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test implicit_presence
protoc -I proto --descriptor_set_out=/tmp/presence.fds proto/person.proto proto/codec_cases.proto
python3 rust_out_person/tests/upb_presence.py /tmp/presence.fds --version 7.35.1
```

### Sparse field numbers in Google's generated Rust bindings

The runtime at `35cb2e0` decodes the full field-number skip range in
Google's MiniDescriptors. On a message with fields 1, 64 and 4095 the
older table builder could encode field 64 as field 2 and expose a received
field 4095 as unknown. The fixed runtime matched Google's Rust and C upb
on typed reads, presence and exact output bytes in 51 cases, including
two oneofs and field 536870911.
[Schemas, exact wire bytes and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-sparse-fields-20261207/README.md)

### Map defaults in Google's generated Rust bindings

For a scalar-valued map, a key-only entry is present and its value is the
declared type's zero value. For example, parsing `0a020807` as a
`map<int32,int32>` under field 1 makes `get(7)` return `Some(0)`. A
subsequent serialize emits `0a0408071000`. A scalar entry with an unknown
field, wrong wire type or unrecognized closed-enum value is retained as a
parent unknown field. A preceding valid entry for that key survives.

Across 59 scalar and enum cases, the kernel's parse result and generated
lookup matched Google Rust and direct C/upb in every case, up from 36.
All five malformed inputs were rejected. Of 54 successful encodings, 48
matched byte for byte. In the other six, the order of fields inside a
forwarded unknown entry differed. Direct C/upb decoded every successful
Rust output to the expected value.
[Fixtures, all 92 results and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-map-defaults-20261207/README.md)

For a message-valued map, a key-only entry gets its own default child.
Accessors can read a proto2 default from it, and editing one child leaves
other keys independent. In strict mode, an incomplete direct required
field in a map value makes the parse fail even if a later fragment fills
the field or a later entry replaces the value. Partial mode returns the
completed value. The generated lookup and parse results matched Google
Rust and direct C/upb on all 105 inputs. Google reparsed all 62 successful
outputs to the expected result. Nine cases differed in the order of tags
inside a forwarded unknown entry. [Map results and mutable API controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-map-message-defaults-20261207/README.md#required-field-checks-during-map-decoding)

### Serialization depth in Google's generated Rust bindings

`serialize()` accepts a present child up to 99 message or group edges below
the root. A message-valued map contributes one edge for its child. Google
upb can parse a singular chain 100 children deep, so successful parsing does
not guarantee that the message can be serialized. At that boundary, a typed
read, `Clone`, and `CopyFrom` still work. `MergeFrom` uses a wire round trip
and panics if encoding or decoding fails, as it does in Google's Rust API.
The encoder matched Google Rust and C/upb on all 126 constructed and parsed
cases, including the two previously divergent map outputs.
[Depth cases, copy and merge controls, and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-encode-depth-20261207/README.md)

### UTF-8 validation in Google's generated Rust bindings

The experimental kernel verifies each singular or repeated string when
its MiniTable requires UTF-8. For a map it checks the linked entry table,
so a `map<string, bytes>` can reject an invalid key and preserve the same
byte sequence in a value. Explicit `NONE` strings can carry arbitrary bytes.
[Editions UTF-8 feature](https://protobuf.dev/editions/features/#utf8_validation)

A single message can mix `VERIFY` and `NONE`. For example, `0a 01 ff`
and `1a 01 ff` are rejected for the strict singular and repeated strings
in the [mixed fixture](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/wire.csv).
Unchecked siblings still accept those bytes. The kernel at `33901a6`
agreed with Google Rust and C upb on all 54 wire cases and all
[72 field decisions](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/typed.csv)
using unmodified protoc 35.1 output.

Use `MiniTable::verifies_utf8` to query a field's policy. Verified
strings in mixed tables carry a marker in the existing `MiniField.sub`
link. Uniform tables keep null string links. The [compatibility checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/README.md)
cover moved fields, address reuse and public struct literals.
[Extension 133](#protobuf-conformance-by-rust-backend) still needs a
registered descriptor for the decoder to recognize the field as a string.

### Reading a generated string as UTF-8

Use `person.name().to_cow_lossy()` when displaying a protobuf string that may
contain invalid UTF-8. Empty, ASCII and other valid UTF-8 borrow the field's
bytes. Invalid sequences produce an owned string with U+FFFD replacements.
The protobuf field keeps its original bytes.

The same `Person` getter and test body passed with fresh protoc 36.2 output
against pbrs and Google's `google-protobuf = 0.36.2-release`. The test checks
the borrowed pointer for a nonempty Unicode name, plus replacement and byte
preservation for malformed input. The checked-in protoc 35.1 consumer also
passed. This covers one generated getter. [Google's API](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/string.rs#L401-L419) · [Consumer test](../rust_out_person/tests/roundtrip.rs) · [Peer replay](evidence/kernel-string-view-20261210/replay.sh)

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip
PROTOC=/path/to/protoc-36.2 bash docs/evidence/kernel-string-view-20261210/replay.sh
```

### Editing repeated messages

Use `iter_mut()` to edit the children of a repeated message field in place.
Each step lends you one child. Finish using it before taking the next step.
This example uses the [Google-generated TestAllTypesProto3](../bench/src/peer_gen/gpb36_tat/generated.rs)
from the [consumer test](../rust_out_person/tests/roundtrip/repeated_mut.rs).

```rust
let mut msg = TestAllTypesProto3::new();
msg.repeated_nested_message_mut().push_default().set_a(7);
let mut children = msg.repeated_nested_message_mut().iter_mut();
while let Some(mut child) = children.next() {
    let value = child.a();
    child.set_a(value + 10);
}
assert_eq!(msg.repeated_nested_message().get(0).unwrap().a(), 17);
```

Call `next_back()` to work from the other end. Both directions reduce the
same remaining `len()`. Use a `while let` loop because a standard Rust
`for` loop would require items that can outlive the next step. If you
already know the index, `get_mut(index)` still edits a single child.

At [`d8bc778`](https://github.com/mingley/pure-protobuf/commit/d8bc7780fe0faa1856d9de9aa23a46e48864fbd5),
pbrs and `google-protobuf 0.36.2-release` both passed [three original
Google tests](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/test/shared/accessors_repeated_test.rs#L250-L308)
and five consumer tests. They cover both directions, empty and exhausted
fields, editing after parsing, early exit and a zero-valued child that
must survive serialization. The [cursor](../src/repeated.rs) stores the
existing field proxy and a range of indices. It reuses checked indexed
mutation for both generated and owned fields.

Run the checked-in cases and the borrow checker examples from the repo root.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip repeated_mut
cargo test --locked -p pbrs --doc iter_mut
```

### Checking whether a map has a key

Use `contains_key` when you only need to know whether an entry exists.
If you also need the value, use `get` once. A stored zero is still present.
Try this with the [generated Person](../rust_out_person/src/lib.rs).

```rust
let mut person = Person::new();
assert!(!person.scores().contains_key("math"));
person.scores_mut().insert("math", 0);
assert!(person.scores_mut().contains_key("math"));
assert_eq!(person.scores().get("math"), Some(0));
```

Both map proxies use the existing lookup path. The
[consumer tests](../rust_out_person/tests/roundtrip/map_membership.rs)
check a borrowed string key, replacement, removal, serialization and an
owned map with 32 integer keys. Run them with the checked-in bindings.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip map_membership
```

### Comparing collection APIs with Google

For the [optional peer comparison](../rust_out_person/tests/compare_collections.sh),
point `PROTOC36` at [protoc 36.2](https://github.com/protocolbuffers/protobuf/releases/tag/v36.2).
The script downloads and verifies five upstream files, generates the
test messages once and runs 11 tests per runtime. Four come directly
from Google, including [integer map membership](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/test/shared/accessors_map_test.rs#L431-L439).
The other seven exercise the same checked-in protoc 36.2 bindings on
both runtimes.
It uses Bash, curl, sha256sum, Cargo and a C compiler for Google's upb.
The broader shared suite stays pinned to v35.1.

```sh
PROTOC36=/path/to/protoc-36.2 bash rust_out_person/tests/compare_collections.sh
```

### Packed repeated scalars in Google's generated Rust bindings

After the `0.2.4` candidate at `9b3b337`, the experimental kernel honors the
message packing default and field override in the generated MiniTable. An
unannotated proto2 repeated int32 emits one tag per element. Its proto3
counterpart emits a single length-delimited segment. Explicit `packed = true`
and `packed = false` select the corresponding wire form in both syntaxes.

An unmodified protoc 35.1 Rust consumer parsed packed-only, expanded-only and
mixed inputs, each carrying the integers 1–4 on three repeated fields. Its
output matched the exact bytes from Google's Rust upb crate
`protobuf 4.35.1-release` and Python upb `7.35.1` for all six syntax/input
combinations. Repeated string and bytes entries retained their individual
length prefixes, including empty entries. Replay the MiniTable and wire
regressions with `cargo test --locked -p pbrs --no-default-features --test upb_kernel repeated_`.
[Wire-format specification](https://protobuf.dev/programming-guides/encoding/) ·
[MiniTable regression](../tests/upb_kernel/mini_table.rs) · [Wire regression](../tests/upb_kernel/decode.rs)

### tonic and pbrs-grpc

Google Rust gRPC is not Tonic. Existing Tonic 0.14+ services using Prost cannot
`impl prost::Message` on these types.

The plugin emits `FooClient`/`FooServer` over
`protobuf-tonic::ProtobufCodec`. The protobuf kernel stays Tonic-free.
`pbrs-grpc` is a separate HTTP/2 gRPC crate over the same `Parse` /
`Serialize` types; it does not use Tonic. `compile_protos` requires `protoc`
for source compilation; `compile_descriptor_set` generates from checked
descriptors without it.

### Layout specialization

In the native Rust bindings, the [generator](../src/codegen/naming.rs)
can group less frequently used fields in separately allocated `Cold`
storage. It uses two rules at `bcfe675`.

- With one to four singular numbers, booleans or enums and at least three other fields,
  the sparse layout keeps those fields inline and moves the rest out.
  This rule excludes MessageSet.
- Otherwise, the split needs at least six eligible fields. The generator
  excludes packed `fixed32`, `fixed64` and `float` fields whose names
  start with `packed_`, and ordinary repeated message fields named
  `repeated_nested_message`. Those stay inline in `TestAllTypesProto3`.

A rename can move one field or change placement for the entire message.
The [dev-loop rename comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/field-names-20261213/README.md)
separates those cases. Measure your generated bindings before applying
a TestAllTypes result to your schema. Google's generated Rust API uses
a separate kernel.

Include empty messages in a layout comparison. A [dev-loop trial on
gRPC's `ScenarioResult`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/field-names-20261213/first-child/README.md)
saved an allocation on populated inputs but increased the cost of dropping
an empty result. All 13 bundled bindings stayed byte-identical.

## Already matching rust_upb

- Native pbrs conformance passes without a skip list. The Google-generated program still skips JSON and text and fails one recommended extension case.
- Plugin TestAllTypes is driven by the runner.
- Recursion limit is 100, matching upb/prost/C++.
- Unknown fields round-trip.
- Truncated packed is a parse error.
- Delimited messages are groups.
- Proto3 explicit presence holds on oneofs / optional.
- Application-level encode/decode of the same-schema `./bench` suite vs the
  crates.io rust+upb wrapper includes packed-fixed32/64/float and unpacked 256.
