<a id="relative-to-upb"></a>

# Use bindings from Google's Rust generator

This page is for projects that must keep the output of `protoc --rust_out`.
You can link that output to a pure Rust runtime in pbrs instead of Google's C
library. This support is **experimental**.

For a new project, use [native pbrs bindings](guides/codegen.md). They have
[the same Rust API](guides/migration.md#from-googles-protobuf-crate) and need
no extra step.

The runtime supports `Parse`, `Serialize`, `Clear`, `proto!`, `ProtoStr` and
`RepeatedView`. The [design decision](decisions/upb-kernel.md) explains how it
is built.

## On this page

- [Which runtime are you measuring?](#which-runtime-are-you-measuring)
- [Prepare the bindings](#prepare-google-generated-bindings)
- [Try the next kernel](#try-the-next-kernel)
- [Conformance results](#protobuf-conformance-by-rust-backend)
- [Strings, presence and other wire behavior](#wire-behavior-of-google-generated-messages)
- [Edit repeated messages and maps](#collection-access)
- [Limits](#native-bindings-and-compatibility-limits)

<a id="same-job-different-object"></a>

## Which runtime are you measuring?

| Rust bindings | Storage and wire operations |
| --- | --- |
| Native `protoc-gen-pbrs` | Rust structs with lazy fields. Generated `merge_inner` parses and `write_to` writes into a buffer. |
| Google `--rust_out` linked to pbrs | [Pure Rust kernel](../src/runtime.rs) with MiniTables and arena-backed slots. See the [Person consumer](../rust_out_person/tests/roundtrip.rs). |
| Google `--rust_out` linked to `protobuf 4.35.1-release` | Google's Rust wrapper owns an arena and pointer, calls C `upb_Decode` and `upb_Encode`, then copies serialized data into a Rust `Vec`. |

Direct C upb measurements exclude the Rust wrapper's per-encode arena
and output copy. Compare [like workloads](benchmarks.md), especially for
[shared buffers](zero-copy.md). Neither pbrs path implements the upb C ABI
or Google's [C++ or Lite kernels](https://protobuf.dev/reference/rust/rust-design-decisions/).

## Prepare Google-generated bindings

With protoc 35 or 36, generate Rust bindings and a descriptor set in
the same invocation. Pass every file declaring an extension as an input.
The build helper uses those declarations to check verified string extensions
without shipping a descriptor pool in the application.

For a checkout next to your project, use the same revision for both dependencies.

```toml
[dependencies]
pbrs = { path = "../pure-protobuf", default-features = false, features = ["rust-out-extensions"] }

[build-dependencies]
pbrs = { path = "../pure-protobuf", default-features = false, features = ["codegen"] }
```

For [person.proto](../proto/person.proto), put this in `build.rs`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto/person.proto");
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("google");
    std::fs::create_dir_all(&out_dir)?;
    let schema = out_dir.join("schema.pb");
    let status = std::process::Command::new("protoc")
        .args(["-I", "proto", "--rust_out"])
        .arg(&out_dir)
        .arg("--rust_opt=experimental-codegen=enabled,kernel=upb")
        .args(["--include_imports", "--descriptor_set_out"])
        .arg(&schema)
        .arg("proto/person.proto")
        .status()?;
    assert!(status.success(), "protoc failed");
    let pool = pbrs::DescriptorPool::from_file_descriptor_set(&std::fs::read(schema)?)?;
    pbrs::codegen::prepare_rust_out_with_extensions(&out_dir, &pool)?;
    Ok(())
}
```

Include the prepared output in `src/lib.rs`.

```rust
extern crate pbrs as protobuf;
include!(concat!(env!("OUT_DIR"), "/google/generated.rs"));
```

Use a dedicated output directory. For schemas without string extensions,
you can omit the runtime feature and descriptor set and call
`pbrs::codegen::prepare_rust_out(&out_dir)?`. This leaves extensions opaque.

[Preparation](../src/codegen/rust_out.rs) updates only `*.u.pb.rs` files
recursively and is safe to repeat. It ties mutable reborrows to the receiver
and lets a consuming `into_view` transfer the original lifetime. It also
lets an owned message release old children on `clear_and_parse`. A mutable
child proxy clears in place. Unprepared proxies fail to compile.
For checked-in bindings, [prepare copies](../rust_out_person/build.rs).
Raw kernel users should review the [arena and slot changes](../CHANGELOG.md#unreleased).

## Try the next kernel

A second kernel gives each field a fixed place in memory, as C upb does. It is
**experimental** and off by default. It leads the best C upb build in
[290 of 310 cases](evidence/kernel-tiny-20270101/), where the default kernel leads 239. Parsed
messages that nobody changes hold more memory. To try it, add one feature to the
dependency from [the setup above](#prepare-google-generated-bindings), and keep
the build script.

```toml
pbrs = { path = "../pure-protobuf", default-features = false, features = ["rust-out-extensions", "fixed-kernel"] }
```

- Your code stays the same. Both kernels have the same API for generated
  messages and pass the same conformance cases.
- The bindings must be prepared by this version of pbrs. Run the build script
  again, or [prepare copies](../rust_out_person/build.rs) of checked-in files.
  Older ones do not compile.
- The feature applies to all Google-generated messages in a program. Native
  bindings do not change.
- Code that builds MiniTables or arenas by hand needs the default kernel.

Some results differ. For example, a message can be written with 100 nested
levels instead of 99, and the memory of replaced child messages is given back.
The [full list](../v4_parity/README.md#differences) compares both kernels with Google's crate. To measure the kernel on
the [benchmark messages](benchmarks/google-kernel.md), run
`bash bench/kernel.sh "$PWD/target/fixed" --fixed-kernel`.

<a id="tests-we-share-with-rust_upb"></a>

## Protobuf conformance by Rust backend

The [runner](../scripts/conformance.sh) uses Google v35.1 through Edition
2023. This repository requires two required runs and one recommended run
with all 5,631 binary/JSON and 909 text cases passing each time.

| `--testee` | Each required run | Recommended run | Repository gate |
| --- | --- | --- | --- |
| [`native`](status.md#protobuf-compatibility) | 6,540 passed | 6,540 passed | Pass |
| `rust-out` | 2,834 passed, 2,796 binary/JSON and 909 text skipped | One UTF-8 failure before text | Fail |
| `rust-out-registered` | 2,835 passed, same skips | Same counts | Fail |
| `rust-out-embedded` | 2,835 passed, same skips | Same counts | Fail |
| `rust-out-formats` | 6,540 passed | 6,540 passed | Pass |

See the [runner summaries](status.md#protobuf-compatibility) for each build.
The stock `rust-out` control runs Google's `conformance_rust.rs` without
extension metadata. It passes the upstream required checks and accepts
invalid UTF-8 in a recommended string-extension case. The
[registered build](../tests/rust_out_conformance/build.rs) collects each
module's descriptor during Rust generation and combines the files once for
build-time registration. The [descriptor check](evidence/scheduling-20261219/extensions/replay.sh)
compares the [combined bytes](evidence/scheduling-20261219/extensions/results.csv)
with a single protoc run over all inputs. The embedded build reads the
generated descriptors at startup. Both reject the invalid bytes.
Only the [formats adapter](../tests/rust_out_conformance/src/formats.rs)
adds JSON and text to that path. Its separate request loop keeps Google's
binary handler and converts between generated types and `DynamicMessage`
through binary serialization using a descriptor pool.

```sh
bash scripts/conformance.sh
bash scripts/conformance.sh --testee rust-out-formats
bash scripts/conformance.sh --testee rust-out-formats --fixed-kernel
```

Use any table row with `--testee`. Each row has the same counts on the
[next kernel](#try-the-next-kernel). Inspect `target/conformance-out/summary.json`
for native results or `target/conformance-<testee>/summary.json` for other modes.
The next kernel adds `-fixed` to the directory.
An [earlier comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/README.md#conformance) includes [native](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/native.json) and
[Google-generated](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-indexed-set/held/rust-out.json) reports. All 6,540 response categories of
the unmodified test program matched Google's Rust/upb peer, including skips.

For application behavior, run `bash scripts/test-rust-out-shared.sh`
([21 upstream suites and one regression](codegen-compatibility.md)) or
`cargo test --test google_shared` ([38 native tests](../tests/google_shared.rs)).
[`v4_parity`](../v4_parity/README.md) compiles Google's own suites against
Google's crate, this kernel and the native bindings. It also lists where
their behavior and memory use differ.

<a id="already-matching-rust_upb"></a>

## Wire behavior of Google-generated messages

<a id="utf-8-validation-in-googles-generated-rust-bindings"></a>

### Validate strings and extensions

[Editions](https://protobuf.dev/editions/features/#utf8_validation) allow `VERIFY` and `NONE` in one message.
`MiniTable::verifies_utf8` reports the policy per field. Singular and
repeated verified strings reject malformed bytes. A `map<string, bytes>`
can reject an invalid key and preserve the same bytes as a value.
See the [mixed inputs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/wire.csv), [policy checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/typed.csv) and
[MiniTable compatibility tests](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-utf8-20261207/field-policy/README.md).

A string extension can look like unknown bytes to the parser. For example,
`aa 08 01 ff` is invalid UTF-8 in the verified extension 133 from the
[conformance suite](#protobuf-conformance-by-rust-backend). [C upb](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-google-conformance-20261207/controls.csv) also needs an extension
registry to reject it.

The [build script above](#prepare-google-generated-bindings) embeds extension
policies on each generated message, including nested types. Each host with
verified string extensions must appear exactly once in the output tree.
A host with only unchecked extensions can be absent. If present, it also
needs `rust-out-extensions` at runtime.
The [helper](../src/codegen/rust_out_extensions.rs) checks for missing or
ambiguous hosts before rewriting bindings.
The application needs no descriptor pool. [Validation](evidence/scheduling-20261219/hosts.py)
cannot distinguish a stale host with the same generated symbol. Generate
the descriptor set and Rust bindings together.

For hosts in another crate, enable `reflect` and `rust-out-extensions`.
Prepare each host with `prepare_rust_out`. Pass the embedded descriptors
of the files declaring the extensions and register the exact host types
before parsing. Imports are included automatically.

```rust
let pool = pbrs::DescriptorPool::from_rust_out(&[
    &generated::__unstable::IMPORTED_EXTENSION_DESCRIPTOR_INFO,
])?;
let mut registry = pbrs::RustOutUtf8Extensions::default();
registry.register_from_pool::<host::Child>(&pool)?;
registry.install()?;
```

Use one coherent schema for each host. Within a pool, duplicate extension
names and a second use of the same host and field number are errors.
Both loaders reject duplicate message or enum names. Repeated named
imports must agree byte for byte outside `source_code_info`. The first
copy with comments or locations supplies that metadata. Options and
unknown fields still count when comparing files.

Both descriptor-based paths reject a verified
string tag outside the host's extension ranges. The build helper checks
all hosts before writing. `register_from_pool` checks the selected host
before adding any of its tags. The pool can be dropped after registration.
When two pools specify different UTF-8 policies for the same generated
host and tag, the second registration fails. An absent declaration
keeps the previous policy. This [comparison](evidence/scheduling-20261219/extensions/registry/)
covers pools registered in one builder. A pool also cannot disable a
[compiled check](evidence/scheduling-20261219/extensions/compiled/).
The [reverse check](evidence/scheduling-20261219/extensions/unchecked/)
prevents either registration method from adding a UTF-8 requirement to
a compiled bytes or unchecked string extension. Undeclared tags remain
available. Regenerate older bindings and update the runtime together for
this protection. Older bindings still work but lack unchecked declarations.

With only the runtime feature, use
[`registry.register::<Host>(number)?`](../src/runtime/extension.rs) for
each verified string extension.
The first lookup freezes the registry, even if empty. Leave bytes and
unchecked strings unregistered. Declared fields take precedence.
[Valid extensions](../tests/rust_out_conformance/src/extensions.rs)
still round-trip as unknown data. For typed access, use
native bindings and their [extension constants](guides/reflection.md#typed-extensions).

### Reading a generated string as UTF-8

For display, `person.name().to_cow_lossy()` borrows valid UTF-8, including
empty strings. Invalid sequences yield an owned string with U+FFFD
replacements. The original bytes survive. Compare [Google's API](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/string.rs#L401-L419)
with the [consumer test](../rust_out_person/tests/roundtrip.rs) and [protoc 36.2 replay](evidence/kernel-string-view-20261210/replay.sh).

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip
PROTOC=/path/to/protoc-36.2 bash docs/evidence/kernel-string-view-20261210/replay.sh
```

<a id="field-presence-with-googles-generated-rust-bindings"></a>

### Field presence and merging

For an implicit proto3 `id`, merging an object with `id = 0` leaves a
destination value of 7 intact. Merging explicit zero on the wire sets it
to 0. An `optional` field or oneof keeps presence at its default.
Run the [regression](../rust_out_person/tests/implicit_presence.rs) against the [presence rules](https://protobuf.dev/programming-guides/field_presence/)
with protoc 35.1 and Python `protobuf==7.35.1`.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test implicit_presence
protoc -I proto --descriptor_set_out=/tmp/presence.fds proto/person.proto proto/codec_cases.proto
python3 rust_out_person/tests/upb_presence.py /tmp/presence.fds --version 7.35.1
```

### Copying an absent child

An absent child returns a default view. Copying it clears the destination.
After `address.copy_from(Person::new().address())`, calling
`address.set_city("y")` must encode `0a 01 79`. A child obtained with
`to_owned()` uses the same [field numbers](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-default-view-copy-20261207/README.md).

<a id="sparse-field-numbers-in-googles-generated-rust-bindings"></a>

### Sparse field numbers

MiniDescriptors encode skipped field numbers. Preserve the declared tags
through field 536870911, including across oneofs. See [wire cases for
sparse schemas](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-sparse-fields-20261207/README.md).

<a id="map-defaults-in-googles-generated-rust-bindings"></a>

### Map defaults and unknown entries

- For field 1 of type `map<int32,int32>`, `0a020807` gives
  `get(7) == Some(0)`. Serializing emits `0a0408071000`. An entry
  with an unknown field, wrong wire type or unknown closed enum value
  [survives as parent unknown data](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-map-defaults-20261207/README.md). A previous valid entry
  survives too. Tags inside the forwarded entry may change order.
- Each missing message value gets a distinct default child. In strict
  mode a missing direct required field can [fail parsing](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-map-message-defaults-20261207/README.md#required-field-checks-during-map-decoding)
  even when a later fragment completes the value or another entry
  replaces it. Partial mode can return the completed value.

<a id="packed-repeated-scalars-in-googles-generated-rust-bindings"></a>

### Packed repeated scalars

For packable scalars, proto2 defaults to expanded encoding and proto3
to packed. `packed` overrides either default. The parser accepts both
forms mixed together and rejects truncated packed data. Each string
and bytes element keeps its length prefix. Delimited messages use groups.
Run `cargo test --locked -p pbrs --no-default-features --test upb_kernel repeated_`
for the [MiniTable](../tests/upb_kernel/mini_table.rs) and [wire](../tests/upb_kernel/decode.rs) checks against the
[encoding rules](https://protobuf.dev/programming-guides/encoding/).

<a id="serialization-depth-in-googles-generated-rust-bindings"></a>

### Serialization depth

`RECURSION_LIMIT` is 100. The parser accepts a singular chain 100 children
deep, while `serialize()` accepts up to **99 message or group edges** below
the root. A message-valued map counts one edge for its child. At the
[boundary](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-encode-depth-20261207/README.md), reads, `Clone` and `CopyFrom` still work. `MergeFrom`
performs a wire round trip and panics if encoding or decoding fails.

## Collection access

### Editing repeated messages

`iter_mut()` lends one child at a time. Finish each edit before advancing
the [cursor](../src/repeated.rs). This [example](../rust_out_person/tests/roundtrip/repeated_mut.rs) uses
[Google-generated TestAllTypesProto3](../bench/src/peer_gen/gpb36_tat/generated.rs).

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

`next()` and `next_back()` reduce the same remaining `len()`. Use
`while let` for these short-lived borrows or `get_mut(index)` for one child.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip repeated_mut
cargo test --locked -p pbrs --doc iter_mut
```

### Checking whether a map has a key

Use `contains_key` for membership. If you need the value, call `get` once.
A stored zero is present in this [Person](../rust_out_person/src/lib.rs) map.

```rust
let mut person = Person::new();
assert!(!person.scores().contains_key("math"));
person.scores_mut().insert("math", 0);
assert!(person.scores_mut().contains_key("math"));
assert_eq!(person.scores().get("math"), Some(0));
```

The [tests](../rust_out_person/tests/roundtrip/map_membership.rs) also exercise replacement, removal and serialization.

```sh
cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip map_membership
```

### Comparing collection APIs with Google

The [optional replay](../rust_out_person/tests/compare_collections.sh) uses [protoc 36.2](https://github.com/protocolbuffers/protobuf/releases/tag/v36.2), Bash, curl,
sha256sum, Cargo and a C compiler. It verifies five downloads and runs
four original Google tests ([repeated edits](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/test/shared/accessors_repeated_test.rs#L250-L308) and [map membership](https://github.com/protocolbuffers/protobuf/blob/v36.2/rust/test/shared/accessors_map_test.rs#L431-L439))
plus seven consumer tests on each runtime. See the [earlier repeated-field
comparison](https://github.com/mingley/pure-protobuf/commit/d8bc7780fe0faa1856d9de9aa23a46e48864fbd5) for the original scope.

```sh
PROTOC36=/path/to/protoc-36.2 bash rust_out_person/tests/compare_collections.sh
```

<a id="gaps-vs-the-upb-kernel-and-vs-google-rust_out"></a>

## Native bindings and compatibility limits

### Views

`FooView` borrows a parsed Rust message. `parse_bytes` can share the
caller's `Bytes`, keeping a larger backing buffer alive. Borrowing a
root directly from the wire remains a [proposal](decisions/borrowed-views.md). Messages own
their allocations. The size limit is `2^31 - 1` bytes.

### Layout specialization

The [native generator](../src/codegen/naming.rs) moves some fields into separately allocated
`Cold` storage.

- With one to four singular numbers, booleans or enums and at least
  three other fields, those scalars stay inline and the rest move out.
  This rule excludes MessageSet.
- Otherwise the split needs six eligible fields, drawn from repeated
  fields and lazy well-known messages. Maps, repeated strings and bytes,
  packed `fixed32`, `fixed64` and `float` named `packed_*`, and ordinary
  repeated messages named `repeated_nested_message` stay inline.

[Renaming a field](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/field-names-20261213/README.md) can change layout. Measure [empty and populated
inputs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/field-names-20261213/first-child/README.md). Default native maps keep the last value per key and can
build a sorted index at 16 entries. Time parsing, first access and repeated
lookups separately.

### tonic and pbrs-grpc

[Generate stubs](guides/codegen.md#choose-the-service-stubs) for
`pbrs-grpc` or choose `emit_tonic_stubs(true)` for Tonic 0.14 via
`protobuf-tonic`. Both use `Parse` and `Serialize`. These types do not
implement `prost::Message`. `compile_protos` requires protoc.
`compile_descriptor_set` uses existing descriptors.

### Scope

- [Edition 2024](edition-2024.md) works in native bindings. Extensions of
  messages from another crate [have limits](edition-2024.md#extensions).
- JSON and text generation can fall back to binary conversion through
  `DynamicMessage`. Resolve nested types by `type_name` in the descriptor
  pool when the raw descriptor set lacks message links.
- [Alloc-only builds](guides/alloc-only.md) require `target_os = "none"` with pointer
  and 32-bit compare-and-swap. Reflection, formats, transport and
  Google-generated bindings require `std`.
- C++ string options `STRING_PIECE`, `CORD` and `VIEW` use ordinary strings.
  See [shared suite exclusions](status.md#skipped-rusttestshared-files)
  for `__internal` and Bazel-qualified `proto!` paths.
- The [recorded fuzz run](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/fuzz-2026-09-28.md) covers a finite corpus. See
  [fuzz targets](../fuzz) for further testing.

## Next steps

- [Upgrade generated code safely](codegen-compatibility.md)
- [Move to native bindings](guides/migration.md#from-googles-protobuf-crate)
- [See kernel benchmarks](benchmarks/README.md)
