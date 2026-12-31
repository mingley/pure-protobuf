# Code Generation and Custom Stubs

Generate Rust messages and native gRPC stubs from a `.proto` file in
[`build.rs`](#using-buildrs). If your build already runs `protoc`, use the
[plugin](#standalone-cli-plugin-protoc-gen-pbrs) or pass a
[checked descriptor set](#generating-from-a-checked-descriptor-set) to Cargo.

- [Choose stubs](#stub-generation-summary), [trim runtime features](#cargo-features)
  or [port a Prost or Tonic build](#parity-with-tonic-build-and-prost-build).
- [Compile imports](#multi-file-protos-and-dependency-handling) or look up
  [output paths and type ownership](../codegen-layout.md).
- Choose storage for [children](#owned-nested-message-fields), [bytes](bytes.md)
  and [maps](maps.md), or [work with repeated fields](#repeated-fields).
- Use [typed extensions](#read-and-write-typed-extensions) or
  [runtime descriptors](#read-and-edit-a-message-with-runtime-descriptors).

<a id="1-using-buildrs-recommended"></a>
<a id="basic-compilation"></a>

## Using `build.rs`

For a self-contained `proto/service.proto` with a service, add these entries
to `Cargo.toml`. Keep the build dependency and runtime on matching versions.

```toml
[dependencies]
pbrs = "0.3"
pbrs-grpc = "0.2"

[build-dependencies]
pbrs = "0.3"
```

Create `build.rs` next to `Cargo.toml`. Pass input files first, then the
include roots where `protoc` resolves imports.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

Include the generated file in `src/lib.rs` or `src/main.rs`.

```rust
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/service.rs"));
}
```

Run `cargo build`. The generator looks for `protoc` in the order
`Config::protoc_path`, `PROTOC`, then `PATH`. Check the selection with
`selected_protoc_path()` and `protoc_version()`. Cargo tracks the inputs
and imports by default.

<a id="2-configuring-stub-flavours"></a>

## Stub Generation Summary

For a service `Foo`, choose one mode on `pbrs::codegen::Config::new()`
before calling `compile_protos`. The last mode selected wins.

| Builder | `--pbrs_opt` | Generated API and runtime |
|---|---|---|
| `.emit_kernel_stubs(true)` or `.stubs(Stubs::Kernel)` (default) | `stubs=kernel` | `Foo`, `FooClient` and `FooServer` over `pbrs-grpc` |
| `.tonic_compat(true)` | `stubs=compat` | Tonic-shaped handlers and clients over `pbrs-grpc` |
| `.emit_tonic_stubs(true)` or `.stubs(Stubs::Tonic)` | `stubs=tonic` | `Foo`, `FooClient` and `FooServer` over Tonic 0.14 via `protobuf-tonic` |
| `.stubs(Stubs::None)` | `stubs=none` | Messages and enums with `pbrs` alone |

For example, generate just the Tonic client and messages in `build.rs`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .build_server(false)
        .compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

Keep the `pbrs` build dependency. Tonic stubs reference `http` and
`tokio-stream` directly, so use these runtime dependencies.

```toml
[dependencies]
pbrs = "0.3"
protobuf-tonic = "0.2"
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }
http = "1"
tokio-stream = "0.1"
```

Both client and server generation default on. Use `build_client(false)`
or `build_server(false)` for one side. Native services return `UNIMPLEMENTED`
for omitted methods by default. Use `generate_default_stubs(false)` to
require handlers and `use_arc_self(true)` for `Arc<Self>` receivers.
For Tonic, `codec_path` overrides `protobuf_tonic::ProtobufCodec`.

## Cargo features

The `pbrs` defaults are `std`, `codegen`, `reflect`, `json`, `text` and
`conformance`. To keep the generator on the build host and retain JSON and
text methods in the application, split the dependencies as follows.
Add the runtime for your chosen service mode if needed.

```toml
[dependencies]
pbrs = { version = "0.3", default-features = false, features = ["json", "text"] }

[build-dependencies]
pbrs = { version = "0.3", default-features = false, features = ["codegen"] }
```

`json` and `text` each enable `reflect`. For binary messages alone, use
`pbrs = { version = "0.3", default-features = false }` at runtime and
turn off generated descriptor and format helpers.

```rust
pbrs::codegen::Config::new()
    .emit_reflection(false)
    .emit_json(false)
    .emit_text(false)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

The plugin accepts `--pbrs_opt=emit_reflection=false,emit_json=false,emit_text=false`.
`no_reflect=true` also disables reflection and defaults JSON and text off.
Binary parsing and serialization remain available.

Disabling defaults alone still uses the standard library. For a target
without it, pair `features = ["alloc-only"]` and `default-features = false`
with `.alloc_only(true)` or `alloc_only=true`. This profile defaults
to binary messages without services or reflection. Host codegen uses `std`.
If both runtime modes unify, `std` wins. See [alloc-only setup](alloc-only.md).

### Safe generated defaults

For bindings under `#![forbid(unsafe_code)]`, opt into field defaults
for messages and cold storage. The default generator uses unsafe zero
initialization. The plugin option is `safe_message_defaults=true`.

```rust
pbrs::codegen::Config::new()
    .safe_message_defaults(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

This keeps the layout, accessors, wire behavior and dependency implementations.
Check construction, parsing and build costs with the
[generated consumers](../../tests/proof/safe_defaults/README.md).

## Generating from a checked descriptor set

Compile the schema and its imports once in a separate build step.

```bash
protoc -I proto --include_imports --descriptor_set_out=proto/service.fds proto/service.proto
```

In `build.rs`, pass include-relative target names. This example generates
messages only. Change the [stub mode](#stub-generation-summary) as needed.

```rust
use pbrs::codegen::{Config, Stubs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Config::new()
        .out_dir(std::env::var("OUT_DIR")?)
        .stubs(Stubs::None)
        .compile_descriptor_set("proto/service.fds", &["service.proto"], &["proto"])?;
    Ok(())
}
```

`compile_descriptor_set` reads the file without running `protoc`. Missing
or malformed descriptors fail generation. Cargo tracks the descriptor and
any available source files under the include roots. Include source info
when creating the set if you need comments or locations later.

`pbrs-grpc` and `protobuf-tonic` also use checked descriptors in their
build scripts, including releases from the older `0.1.0-alpha.2` onward.
The older `0.1.0-alpha.1` release still needs `protoc`. Direct `.proto` compilation, the
plugin and the command to refresh `service.fds` above require `protoc`.
See the [support matrix](../../README.md#support-matrix) and
[Rust frontend review](../rust-frontend.md).

<a id="4-standalone-cli-plugin-protoc-gen-pbrs"></a>

## Standalone CLI plugin (`protoc-gen-pbrs`)

### Installation

From this repository, install the binary and put it on `PATH`.

```bash
cargo install --path . --bin protoc-gen-pbrs
```

### Invocation

Create the output directory first. This example emits native stubs and
includes imported non-WKT messages and enums in the service file.

```bash
mkdir -p gen
protoc \
  --pbrs_out=./gen \
  --pbrs_opt=stubs=kernel,emit_deps=true \
  --proto_path=./proto \
  ./proto/service.proto
```

Separate options with commas or repeat `--pbrs_opt`. See the
[builder options](#parity-with-tonic-build-and-prost-build) for selectors
and attributes containing commas.

<a id="3-multi-file-protos-and-dependency-handling"></a>

## Multi-file protos and dependency handling

List every local file whose definitions this crate owns. Include roots
let `protoc` find dependencies. They do not request output for every file.
For example, using the [layout fixtures](../../tests/fixtures/codegen-layout/README.md)
as your `proto/` directory, compile all three targets in one call.

```rust
pbrs::codegen::Config::new().compile_protos(
    &[
        "proto/pkg_a/common.proto",
        "proto/pkg_b/common.proto",
        "proto/pkg_b/service.proto",
    ],
    &["proto"],
)?;
```

Include the registry once at the **crate root**. Generated references
such as `crate::pkg::a::CommonMsg` resolve through it.

```rust
include!(concat!(env!("OUT_DIR"), "/mod.rs"));
```

Use `.extern_path` when a dependency already has Rust bindings. For one
standalone target, `.emit_deps(true)` (`emit_deps=true` or
`PURE_PROTOBUF_EMIT_DEPS=1`) includes non-WKT dependencies in that output.
With several targets it can generate duplicate types. See the
[import rules](../codegen-layout.md#imports-and-re-exports).

### Shared Google protobuf types

A single target includes its imported well-known types (WKTs). Multiple
targets share one generated owner per imported `google.protobuf` file
through `mod.rs`. For schemas such as `timestamp.proto`, you can instead
reuse the runtime's bindings with the default `conformance` feature.

```rust
pbrs::codegen::Config::new()
    .extern_path(".google.protobuf", "::pbrs::wkt")
    .compile_protos(&["proto/event.proto"], &["proto"])?;
```

Keep tooling schemas such as `descriptor.proto` in the generated set
or supply a separate module. See [WKT ownership and mapping limits](../codegen-layout.md#well-known-types).

### Shared descriptor storage

By default, each reflective source embeds `FILE_DESCRIPTOR_SET`.
For several sources, use `.shared_descriptor_set(true)` or
`shared_descriptor_set=true` to store the bytes and lazy pool once.
The root registry includes the helper. See [manual includes and reserved names](../codegen-layout.md#descriptor-storage).

### Generated names and regeneration

Use the generated nesting module (`parent::Child`). Flat implementation
names can change as the schema grows. When regenerating, check
[namespace collisions](../../tests/proof/namespace_symbols/README.md)
and [field views](../../tests/proof/field_views/README.md).
The [layout reference](../codegen-layout.md#rust-names) covers renames
and the `impl_generated_message!` forms.

Regenerate with a matching runtime. New lazy setters use `LazyMsg::set_owned`
and packed parsers use `append_fixed_span`. Both require a runtime newer
than `pbrs` 0.2.4. Older generated bindings still work with the new runtime.
For unreleased features, use the same checkout for both dependencies.

## Message storage and type names

### Owned nested message fields

| What the application does | Starting point | Cost to check |
|---|---|---|
| Reads the root or forwards most messages | Default lazy storage | First access constructs and caches each child it visits. |
| Reads a few known children | [`boxed(path)`](#box-selected-nested-fields) | Parsing constructs those children on every call. |
| Traverses or edits most children | `owned_message_fields(true)` | Parsing constructs all singular children, including unread ones. |

```rust
pbrs::codegen::Config::new()
    .owned_message_fields(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

The plugin accepts `owned_message_fields=true`. There is no environment
override. Lazy and owned fields share the accessor API, validation and
recursion limits. Regenerated lazy getters reuse parse-time validation.
A first read leaves deeper children deferred until accessed. The
validation flag can add eight bytes to a child allocation.

Only generated singular children change storage. Repeated children keep
their list layout. Imported types retain their own profile. To construct
a whole tree at parse time, generate every participating type with that
profile. An `Any` still requires unpacking its payload.

Keep the input buffer for byte-for-byte forwarding. An unchanged lazy
child can retain even a [non-minimal tag](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/bounded-tags-20261212/README.md#forwarding-a-lazy-child) after a read. Edits,
owned children and map entries can re-encode the wire. The compact owned
size cache skips sizes at least `u32::MAX` and still reports full `u64` sizes.

Measure parsing, first access on fresh inputs, repeated access and
encoding separately. See the [benchmark table](../benchmarks.md),
[commands](../benchmarks/running.md#message-codecs) and
[Prost comparisons](../../tests/proof/owned_messages/README.md).
Earlier experiments cover [first and cached reads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/codec-first-read-20261212/README.md)
and [queries with `Any` payloads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/adoption-child-cost-20261212/README.md).

### Box selected nested fields

To parse just the `metadata` child eagerly, use `boxed=.example.Request.metadata`
or the following builder call.

```rust
pbrs::codegen::Config::new()
    .boxed(".example.Request.metadata")
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

This field uses `Option<Box<T>>`. Other singular message fields stay lazy
unless `owned_message_fields(true)` already covers them. Maps and repeated
fields keep their storage. Groups already use eager boxes.

Use [protobuf selectors](#selectors-and-attributes), including
`Parent.choice.child` for a real oneof and `Parent.child` for a synthetic
optional oneof. Check both [duplicate child occurrences](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md)
and [empty children beside large payloads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/native-self-parse-20261207/empty-child-backing/README.md). The tradeoff depends
on how much data you forward unread.

### Replace a child message

A generated setter replaces the whole child, drops the old wire data and
can reuse the previous allocation. Setting an empty child still marks it
present. Use the mutable accessor to edit an existing child.

### Message names, type URLs and enum prefixes

Enable `pbrs::Name` for messages you pack in `Any`. Enum prefix retention
is independent. Both options default off.

```rust
pbrs::codegen::Config::new()
    .enable_type_names()
    .type_name_domain(["."], "types.example")
    .retain_enum_prefix()
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

For `example.Outer.Inner`, `Name::NAME` is `"Inner"` and `Name::PACKAGE` is
`"example"`. `Name::full_name()` returns `"example.Outer.Inner"`. The default
URL is `/example.Outer.Inner`. The rule above produces
`types.example/example.Outer.Inner`. A domain rule alone does not enable
`Name`. Existing `MessageName` and `FULL_NAME` remain available either way.

Domain matching tries the exact protobuf name, suffixes, package or parent
prefixes, then `.`. The first rule for the selected matcher wins. A trailing
slash in a domain is literal. Imported and external types keep their own
implementations and URLs.

`retain_enum_prefix()` changes `STATE_READY` from `State::Ready` to
`State::StateReady`. The numbers, aliases, unknown values and protobuf
names stay the same. The plugin accepts the same options.

```bash
--pbrs_opt=enable_type_names=true,retain_enum_prefix=true,type_name_domain=.=types.example
```

With `conformance`, the runtime WKTs implement `Name` with the
`type.googleapis.com` domain. `Any::to_msg` checks the full name after
the final slash and accepts other domains for the same type.

```rust
use pbrs::wkt::{Any, Timestamp};

let mut timestamp = Timestamp::new();
timestamp.set_seconds(42);
let packed = Any::from_msg(&timestamp)?;
let decoded = packed.to_msg::<Timestamp>()?;
assert_eq!(decoded, timestamp);
```

For the gRPC helper type, use
`pbrs_grpc::pb::Any::pack_with(T::type_url(), &message)`.

## Repeated fields

Use [`push` or `extend`](#append-repeated-values) to append, [`set`](#edit-a-repeated-number-in-place)
to edit, [`copy_from`](#copy-a-repeated-field) to replace the list, and
[`clear`](#reuse-or-release-a-list-of-messages) to reuse list capacity. Compare [float bits](#compare-packed-floats-by-their-bits)
when NaN payloads matter.

### Append repeated values

For [`Ids`](../../proto/codec_cases.proto) with `repeated int64 ids = 1;`,
`push` adds one ID and `extend` appends a batch. `set_ids` replaces all IDs.

```rust
let mut message = Ids::new();
message.ids_mut().push(7);
let batch = [11, 13, 17];
message.ids_mut().extend(batch.iter().copied());
assert_eq!(message.ids().iter().collect::<Vec<_>>(), [7, 11, 13, 17]);

message.set_ids([2, 3]);
assert_eq!(message.ids().iter().collect::<Vec<_>>(), [2, 3]);
```

`iter().copied()` lets the vector reserve space for the whole slice.
A filtered iterator can grow the buffer as it goes. See the
[append comparison for fresh and parsed messages](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/repeated-extend-20261212/README.md).

### Edit a repeated number in place

Check the length before `set`. An out-of-bounds index panics.

```rust
let mut message = Ids::new();
message.ids_mut().extend([7, 11, 13]);
if message.ids().len() >= 2 {
    let mut ids = message.ids_mut();
    ids.set(0, 17);
    ids.set(1, 19);
}
assert_eq!(message.ids().iter().collect::<Vec<_>>(), [17, 19, 13]);
```

Reading or editing a packed field can decode its values. Even taking a
mutable view discards the saved encoding. Prefer `ids()` for reads.
Unchanged fields can reuse packed bytes, but each `serialize()` still
creates a message buffer. Keep the result if you need it twice.

After replacing a `fixed32` batch, `serialized_len()` or the first write
can allocate a packed copy even with spare output capacity. Measure the
setter and first write together. See the [buffer reuse example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fixed-20261212/README.md#reuse-a-buffer-when-sending-several-messages).

### Copy a repeated field

`dest.ids_mut().copy_from(source.ids())` replaces the field in order
and can reuse numeric capacity. An empty source clears the field. A
first read of packed source data can still allocate.

For `message Packet { repeated bytes chunks = 1; }` with default storage,
the destination owns the copied bytes after the source and its buffer
are dropped. This example requires the unreleased `main` runtime.

```rust
let mut source = Packet::new();
source.chunks_mut().push(vec![0xff, 0x00]);
source.chunks_mut().push(vec![42]);

let mut dest = Packet::new();
dest.chunks_mut().push(vec![7]);
dest.chunks_mut().copy_from(source.chunks());
drop(source);

assert_eq!(dest.chunks().len(), 2);
assert_eq!(dest.chunks().get(0).unwrap().as_bytes(), &[0xff, 0x00]);
assert_eq!(dest.chunks().get(1).unwrap().as_bytes(), &[42]);
```

Pass an owned `Vec<u8>` to `push` to transfer a single payload directly.

### Reuse or release a list of messages

`batch.children_mut().clear()` keeps the list allocation for the next
batch. `batch.set_children([])` returns that storage to the allocator.
Both remove all children. Try both with the bundled `ListValue` and
default features.

```rust
use pbrs::gencode::{ListValue, Value};

let mut list = ListValue::new();
list.values_mut().push(Value::new());
list.values_mut().clear();
assert!(list.values().is_empty());

list.values_mut().push(Value::new());
list.set_values([]);
assert!(list.values().is_empty());
```

Even a short list can reserve extra space when a large field follows on
the wire. See [retained memory and the next insert](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/repeated-child-clear-20261214/README.md).

### Parse large fixed-width arrays

For `Bytes` input, `parse_bytes` can share the first packed fixed-width
run if it is at least 32 KiB and covers at least a quarter of the frame.
A slice can retain a larger backing allocation. Use `parse(&frame)` for
a private copy. Access and mutation can still allocate.
[Compare time and memory](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fixed-shared/README.md).

### Choose a type for negative numbers

For a new field carrying small negative `i64` values, consider `sint64`.
A packed field numbered 1 containing just `-1` takes three bytes with
`sint64` and twelve with `int64`, including the tag and length.
[ZigZag encoding](https://protobuf.dev/programming-guides/encoding/#signed-integers)
maps `-1` to `1`, so an `int64` reader would see a positive value.
Migrate with a new field number.

### Compare packed floats by their bits

Use `to_bits()` for a bitwise round trip.
Numeric equality treats signed zeros as equal and NaN as unequal to itself.
This example uses the bundled `TestAllTypesProto3` with default features.

```rust
use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};

fn main() {
    let bits = [0x7fc0_0001, 0x8000_0000];
    let mut message = TestAllTypesProto3::new();
    message.set_packed_float(bits.map(f32::from_bits));

    let wire = message.serialize().unwrap();
    let parsed = TestAllTypesProto3::parse(&wire).unwrap();
    assert!(parsed.packed_float().iter().map(f32::to_bits).eq(bits));
}
```

For `repeated float samples`, use `set_samples` and `samples`. For `double`,
compare `f64::to_bits`. JSON encodes all NaNs as `"NaN"` and loses their
payload bits.

## Match on a oneof

Each oneof has an accessor that returns an enum in the module named after
the message. `not_set` means that no member is set. The enum borrows from the
message, so it does not copy strings or messages.

```rust,ignore
// message Event { oneof payload { string text = 1; Image image = 2; } }
use demo::event::{PayloadCase, PayloadOneof};

match event.payload() {
    PayloadOneof::Text(text) => println!("{text}"),
    PayloadOneof::Image(image) => println!("{}", image.url()),
    _ => println!("empty"),
}
assert_eq!(event.payload_case(), PayloadCase::Text);
```

Both enums are non-exhaustive, so a match needs a `_` arm. Set a member with
its own setter, such as `set_text`, which clears the others.

## Extensions and reflection

### Read and write typed extensions

The generator emits an `ExtensionId` constant for each extension, with the
API of [Google's Rust extensions](https://protobuf.dev/reference/rust/rust-generated/).
This needs `pbrs` 0.3.0, which is unreleased. Use a binary crate next to
this repository. In `Cargo.toml`, point both dependencies at the same checkout.

```toml
[dependencies]
pbrs = { path = "../pure-protobuf" }

[build-dependencies]
pbrs = { path = "../pure-protobuf" }
```

Save [request.proto](typed-extensions/request.proto) as `proto/request.proto`.
It adds eight fields to `demo.Request`. Generate it from `build.rs`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new().compile_protos(&["proto/request.proto"], &["proto"])?;
    Ok(())
}
```

In `src/main.rs`, use the constants to read, set and clear values.

```rust
mod pb {
    include!(concat!(env!("OUT_DIR"), "/request.rs"));
}

use pb::{CLOCK_OFFSET_MS, FLAGS, LATENCY_MS, ORIGIN, REQUEST_ID, SAMPLE_RATE, TAGS, TRACE_ENABLED};
use pbrs::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut request = pb::Request::new();
    assert!(!SAMPLE_RATE.has(&request));
    assert_eq!(SAMPLE_RATE.get(&request), 0.25_f32);
    assert!(LATENCY_MS.get(&request).is_nan());

    REQUEST_ID.set(&mut request, u64::MAX);
    TRACE_ENABLED.set(&mut request, false);
    CLOCK_OFFSET_MS.set(&mut request, -3);
    FLAGS.set(&mut request, 0x8000_0001);
    ORIGIN.get_mut(&mut request).set_host("a.example");
    TAGS.get_mut(&mut request).push("blue");
    TAGS.get_mut(&mut request).push("green");

    let mut received = pb::Request::parse(&request.serialize()?)?;
    assert_eq!(REQUEST_ID.get(&received), u64::MAX);
    assert_eq!(CLOCK_OFFSET_MS.get(&received), -3);
    assert_eq!(FLAGS.get(&received), 0x8000_0001);
    assert_eq!(ORIGIN.get(&received).host(), "a.example");
    assert_eq!(TAGS.get(&received).len(), 2);
    assert!(TRACE_ENABLED.has(&received));
    assert!(!TRACE_ENABLED.get(&received));

    TRACE_ENABLED.clear(&mut received);
    assert!(!TRACE_ENABLED.has(&received));
    assert!(TRACE_ENABLED.get(&received));
    Ok(())
}
```

Run `cargo run`. `has` distinguishes an explicit default from an absent
field, and isn't available for repeated extensions. `get_mut` is available
for messages and repeated extensions. Clearing the flag restores `true`. A
sender can also send NaN explicitly. Test NaN with `is_nan()` and signed
zero with `to_bits()`.

- **Names.** The constant is the field name in upper snake case, at the root
  of the package. An extension declared inside a message is in that message's
  module, such as `request::TRACE`. A name that is already taken gets a
  trailing underscore.
- **Other files.** The extension, its message and its value type can be in
  different files. Generate them together or map them with
  [`extern_path`](../codegen-layout.md). Otherwise the extension gets
  no constant.
- **Storage.** A message in a proto2 or Edition 2023 file also has accessors
  for the extensions generated with it. Edition 2024 files and messages from
  another crate use constants only, and the wire records stay among the
  unknown fields until you edit them. The first read of a message or
  repeated extension decodes it, and later reads reuse the result.
- **Mismatched data.** Google's parser rejects a message whose extension has
  invalid UTF-8 or a malformed nested message. Constants skip such a record
  and leave it among the unknown fields. Undeclared numbers of a closed enum
  stay there too.

Extensions of messages in Edition 2024 files don't appear in JSON output.
See the [Edition 2024 limits](../edition-2024.md#53-generated-code-extension-status).

### Read and edit a message with runtime descriptors

For binary messages described by a `FileDescriptorSet`, enable `reflect`
on the runtime. The default features already include it.

```toml
[dependencies]
pbrs = { version = "0.3", default-features = false, features = ["reflect"] }
```

To edit [`example.Person.name`](../../proto/person.proto), use the generated
`FILE_DESCRIPTOR_SET` or run
`protoc -I proto --include_imports --descriptor_set_out=person.fds proto/person.proto`.
Look up the field once. `DynamicMessage::parse_with_pool` reuses the
compiled field table when given the descriptor and its original pool.

```rust
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use std::sync::Arc;

fn rename_people<'a>(
    descriptors: &[u8],
    messages: impl IntoIterator<Item = &'a [u8]>,
    name: &str,
) -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(descriptors)?);
    let person = pool.get_message("example.Person").ok_or("missing example.Person")?;
    let field = person.field_by_name("name").ok_or("missing name")?.number;
    let mut output = Vec::new();
    for wire in messages {
        let mut message = DynamicMessage::parse_with_pool(person.clone(), Some(pool.clone()), wire)?;
        message.set(field, Value::String(name.into()));
        output.push(message.serialize()?);
    }
    Ok(output)
}
```

`DynamicMessage::parse_with` builds a table per call for a standalone
descriptor. The [Prost reflection tests](../../tests/proof/prost_parity/tests/reflection.rs)
check string edits, explicit zero presence and unknown varints in both
directions.

### Descriptor sharing and lazy loading

Each generated `generated_pool()` initializes on first reflection use.
`DescriptorPool::from_file_descriptor_set` can reuse an exact byte match.
The process cache retains up to 64 sets, including their original bytes,
for its lifetime. A different schema mapping to an occupied slot requires
a fresh parse each time. Hold an `Arc` for each active schema to avoid
relying on cache hits. Malformed inputs still fail on load.

`register_message` and `register_enum` copy on write. When reloading a
schema, register changes on a clone and keep the previous pool and
descriptors for in-flight work. `register_message` returns a descriptor
owned by that pool. See [descriptor sharing measurements](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/gn-03-descriptor-sharing.md).

### Read and append a repeated extension

[Google's Edition 2024 test schema](../../vendor/google/rust/test/extensions.proto)
defines a repeated `int32` extension at tag 801. From the repository root,
use `protoc` 35.1 to generate its descriptors.

```sh
protoc -Ivendor/google --descriptor_set_out=extensions.fds rust/test/extensions.proto
```

Wrap `DescriptorPool::from_file_descriptor_set` in `Arc::new` as above.
`DescriptorPool::get_extension` returns the host and field descriptor.
On the message itself, use `get_repeated` because `get_extension` returns
no value for a list. Pass an empty `wire` slice for a new message.

```rust
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use std::sync::Arc;

fn append_reading(
    pool: &Arc<DescriptorPool>,
    wire: &[u8],
    reading: i32,
    output: &mut Vec<u8>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let (host, field) = pool
        .get_extension("third_party_protobuf_rust_test.repeated_i32_extension")
        .ok_or("missing repeated_i32_extension")?;
    let mut message = DynamicMessage::parse_with_pool(host, Some(pool.clone()), wire)?;
    let previous = message.get_repeated(field.number).unwrap_or_default().len();
    message.push(field.number, Value::Int32(reading));
    output.clear();
    message.encode(output)?;
    Ok(previous)
}
```

The new value follows existing packed and expanded records in wire order.
`encode` appends, so `output.clear()` starts a fresh message and retains
capacity. `message.clear_extension(field.number)` removes all readings.
[Compare with C++ and Python upb](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/reflection-packed-20261213/README.md#check-the-repeated-extension).

### Which Value should I push?

Use the type from the descriptor. For example, append a `fixed32` with
`message.push(field.number, Value::Uint32(42))`. `push` accepts a mismatched
variant. For packed fields the writer skips it when sizing and encoding,
omitting the whole field if no values match.

| Protobuf | Typed extension on `main` | Dynamic value |
|---|---|---|
| `uint32`, `fixed32` | `u32` | `Value::Uint32(u32)` |
| `uint64`, `fixed64` | `u64` | `Value::Uint64(u64)` |
| `int32`, `sint32`, `sfixed32` | `i32` | `Value::Int32(i32)` |
| `int64`, `sint64`, `sfixed64` | `i64` | `Value::Int64(i64)` |
| `float` | `f32` | `Value::Float(f32)` |
| `double` | `f64` | `Value::Double(f64)` |
| `bool` | `bool` | `Value::Bool(bool)` |
| `enum` | Unsupported | `Value::Enum(i32)` with the numeric value |

### Find the source of a field

For editors and schema browsers, include source locations. Omit
`--include_source_info` to save space for binary parsing alone.

```sh
protoc -I proto --include_imports --include_source_info \
  --descriptor_set_out=person-source.fds proto/person.proto
```

With `reflect`, look up the declaration and leading comment.

```rust
use pbrs::DescriptorPool;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("person-source.fds")?;
    let pool = DescriptorPool::from_file_descriptor_set(&bytes)?;
    let person = pool.get_message("example.Person").ok_or("missing Person")?;
    let field = person.field_by_name("name").ok_or("missing name")?;
    println!("{} at {:?}", person.file_name, field.span());
    if let Some(comment) = field.leading_comments() {
        println!("{comment}");
    }
    Ok(())
}
```

Spans are zero-based. A single line uses `[line, start_column, end_column]`.
A multiline span uses `[start_line, start_column, end_line, end_column]`.
An empty span means the location is unavailable.

Get the original locations in order with `pool.get_file("person.proto")`
and `file.source_code_info()`. If several share a path, `find_location`
returns the first. Reflected declarations combine comments for the path
and can inherit comments from the name while retaining the declaration span.

## Parity with tonic-build and prost-build

Use `pbrs::codegen::Config` for the builder methods below. `boxed`,
`bytes`, `btree_map`, `safe_message_defaults`, `alloc_only` and
`disable_comments_for` are available from `pbrs` 0.2.1. For generated
defaults without unsafe blocks, see [safe defaults](#safe-generated-defaults).

| Build task | Builder or plugin setting |
|---|---|
| Compile sources or an existing descriptor | `compile_protos(protos, includes)` or `compile_descriptor_set(path, targets, includes)` for `compile_fds` |
| Configure compilation | `protoc_arg` adds a compiler argument. `emit_rerun_if_changed(false)` disables Cargo tracking. |
| Save output | `out_dir` defaults to `OUT_DIR`. `include_file` names the registry (`mod.rs`). `file_descriptor_set_path` writes an additional descriptor copy. |
| Import bindings | `extern_path(".pkg", "crate::pkg")` or `extern_path=.pkg=crate::pkg`. `compile_well_known_types(false)` is equivalent to `no_wkt(true)`. |
| Choose services | [Stub modes](#stub-generation-summary), `build_client=false`, `build_server=false`, `generate_default_stubs=false`, `use_arc_self=true` and `codec_path` |
| Choose field storage | `boxed(path)`, `bytes(paths)` and `btree_map(paths)`. Plugin examples are `boxed=.pkg.Parent.child`, `bytes=.pkg.Parent.payload` and `btree_map=.pkg.Parent.lookup`. |
| Filter source docs or derives | `disable_comments_for(paths)` and `skip_debug_for(paths)` correspond to Prost's `disable_comments(paths)` and `skip_debug(paths)`. |

[Selected bytes](bytes.md) use `ProtoBytes` with shared getters and keep
the borrowed singular `&[u8]` API. [Ordered maps](maps.md) use `TreeMap`
with unique keys. See the [generated consumer tests](../../tests/proof/codegen_parity/README.md).

There are no `service_generator` callbacks, `default_package_filename`,
`format(bool)`, `build_transport` or RPC path overrides. File names follow
input files, including package-less schemas. Full RPC paths come from
descriptors. Use native `Channel` dialers or Tonic's transport builders
and [manual dispatch](#manual-service) for custom routing.

### Selectors and attributes

Match protobuf names before Rust renaming. `.` matches all items,
`.pkg.Msg` matches that qualified prefix and `Msg.field` matches that
suffix in any package. Matching uses whole components, so `field` skips
`other_field`. Matching attributes within each option keep call order.

- `type_attribute` covers messages and enums. Use `message_attribute` or
  `enum_attribute` for just one kind.
- `field_attribute` applies to private storage, including cold fields.
  Select a oneof member by its field name. Native oneofs have separate
  fields and no group field. The [oneof enum](#match-on-a-oneof) is a view.
- `client_attribute` and `server_attribute` target generated structs by
  service name. `client_mod_attribute` and `server_mod_attribute` are
  aliases because pbrs emits no separate client or server modules.

Use `--pbrs_opt=type_attribute=.pkg.Type=#[...]` for a simple attribute.
The Rust builder accepts commas directly, as in
`#[allow(dead_code, unused_variables)]`. The plugin treats them as
separators. For any of the six attribute kinds above, pass UTF-8 bytes
as hex in `<option>_hex=<path-hex>=<attribute-hex>`. For example,
`type_attribute_hex=2e=235b646f63203d2022cebb2c20e99baa225d` applies
`#[doc = "λ, 雪"]` to every type.

### Comments and Debug

Each call to `disable_comments_for` or `skip_debug_for` replaces its list.
An empty list resets it. The plugin takes repeated
`disable_comments_for=.pkg.Type` and `skip_debug_for=.pkg.Type` options.

- `disable_comments_for([".pkg.Internal", "Public.note"])` suppresses
  matching source comments. `disable_comments(true)` overrides selectors.
  Synthetic API docs and user attributes remain. Include comments in
  the input with `include_source_info(true)` or `preserve_comments(true)`.
  See the [comment selector tests](../../tests/proof/comment_selectors/README.md).
- `skip_debug_for([".pkg.Internal", "Status"])`, added after 0.2.2,
  suppresses generated `Debug` for selected messages and enums.
  `skip_debug(true)` suppresses it globally for messages. Native
  `Message: Debug` requires your own implementation for every affected
  message. Provide one for enums where another derive needs it.
  Prost also checks generated oneof enums against the parent path.

<a id="5-writing-a-service-without-codegen"></a>

<a id="manual-service"></a>

## Writing a service without codegen

Implement `Service` and match `Rpc::method` for custom routing. This
example serves `/echo.Echo/Echo` using bundled messages. Request and
response types must implement `CodecMessage`. A raw `Vec<u8>` alone
does not qualify.

```rust
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Request, Response, Rpc, Service};

#[derive(Clone)]
struct RawEchoService;

impl Service for RawEchoService {
    const NAME: &'static str = "echo.Echo";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Echo" => {
                rpc.unary(|req: Request<HelloRequest>| async move {
                    let mut reply = HelloReply::new();
                    reply.set_message(req.get_ref().name());
                    Ok(Response::new(reply))
                }).await;
            }
            _ => rpc.unimplemented(),
        }
    }
}
```
