# Code Generation and Custom Stubs

Generate Rust messages and service stubs with `pbrs::codegen` in `build.rs`,
or use `protoc-gen-pbrs` in an existing compiler pipeline. Inputs can be
`.proto` files or a checked descriptor set. Native gRPC stubs are the default;
Tonic stubs and messages-only output are explicit options.

`boxed`, `bytes`, `btree_map`, `safe_message_defaults`, `alloc_only`, and
`disable_comments_for` are available starting in `pbrs` 0.2.1.

| Need | Read |
|---|---|
| Pick native, tonic or messages-only output | [Stub modes](#stub-generation-summary) |
| Read or mutate nested messages efficiently | [Lazy and owned storage](#owned-nested-message-fields), [selected fields](#box-selected-nested-fields) |
| Check extension presence and defaults | [Typed Edition 2024 extensions](#read-and-write-typed-extensions) |
| Append a batch to a repeated field | [Append repeated values](#append-repeated-values) |
| Empty a list and manage its memory | [Reuse or release a list of messages](#reuse-or-release-a-list-of-messages) |
| Check signed zero and NaN payloads | [Compare packed floats by their bits](#compare-packed-floats-by-their-bits) |
| Replace a list with another message’s values | [Copy a repeated field](#copy-a-repeated-field) |
| Retain selected byte payloads beyond a message | [Selected byte storage](bytes.md) |
| Store unique map entries in key order | [Ordered maps](maps.md) |
| Forbid unsafe code in generated bindings | [Safe generated defaults](#safe-generated-defaults) |
| Reduce generated metadata and format helpers | [Cargo features](#cargo-features) |
| Generate native messages without target std | [Alloc-only setup](alloc-only.md) |
| Generate without `protoc` during the application build | [Checked descriptor sets](#generating-from-a-checked-descriptor-set) |
| Port a `prost-build` configuration | [Builder compatibility](#parity-with-tonic-build-and-prost-build) |

---

## 1. Using `build.rs` (Recommended)

For most crates, generate code from `build.rs`. Add `pbrs` as a build
dependency and add the runtime crates your generated code will use:

```toml
[dependencies]
pbrs = "0.2"
pbrs-grpc = "0.1"

[build-dependencies]
pbrs = "0.2"
```

### Cargo features

The default `pbrs` feature set is source-compatible with earlier releases: it
includes `std`, `codegen`, `reflect`, `json`, `text`, and the bundled conformance
gencode. Use that default when you run `pbrs::codegen` from `build.rs` and also
compile generated code in the same crate.

For split runtime/build setups, keep code generation on the build-dependency and
trim the runtime dependency:

```toml
[dependencies]
pbrs = { version = "0.2", default-features = false, features = ["json", "text"] }

[build-dependencies]
pbrs = { version = "0.2", default-features = false, features = ["codegen"] }
```

`json` and `text` imply `reflect`, which current generated files need for
descriptor-backed format helpers. A runtime crate that only uses the core
binary wire API can depend on `pbrs = { version = "0.2", default-features =
false }`; that profile does not compile the generator, descriptor pool, JSON,
text, or bundled conformance gencode. It still uses std. For explicit
`alloc-only` runtime dependencies and `Config::alloc_only(true)` output, see
the [Cortex guide](alloc-only.md). Host code generation uses std separately;
the `std` feature wins if both runtime modes are enabled.

Codegen can also emit a smaller accessor-only surface:

```rust
pbrs::codegen::Config::new()
    .emit_reflection(false)
    .emit_json(false)
    .emit_text(false)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

The plugin equivalents are:

```bash
--pbrs_opt=emit_reflection=false,emit_json=false,emit_text=false
```

Defaults stay source-compatible: reflection bytes plus JSON and text methods
are still emitted unless you opt out. `no_reflect=true` remains supported as a
shorthand for disabling reflection and, unless separately requested, generated
JSON/text methods.

### Safe generated defaults

Use this option when the consuming crate requires `#![forbid(unsafe_code)]`
in its generated bindings:

```rust
pbrs::codegen::Config::new()
    .safe_message_defaults(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

It uses field defaults for messages and cold storage instead of generated
unsafe zero initialization. Runtime dependencies retain their own unsafe
implementations. Message layouts, accessors and wire behavior stay the same.
The default is `false`; the plugin option is `safe_message_defaults=true`.
Check construction, parsing and consumer build costs before choosing this
profile; removing generated unsafe code does not establish a speedup. The
[consumer proof](../../tests/proof/safe_defaults/README.md) covers lazy,
owned and selected boxed fields.

### Shared descriptor storage

With `Config::shared_descriptor_set(true)` (plugin
`shared_descriptor_set=true`), reflective multi-file generation emits one
`__pbrs_shared_descriptors.rs` helper. The root registry includes its private
`__pbrs_shared_descriptors` module; each file retains the public
`FILE_DESCRIPTOR_SET` constant as an alias and obtains the same lazily initialized
`Arc<DescriptorPool>` from that helper. Include the registry at crate root:

```rust
include!(concat!(env!("OUT_DIR"), "/mod.rs"));
```

This option is off by default and has no environment-variable equivalent.
Single-file requests remain byte-identical and self-contained, including with
the option enabled. Reflection-free generation emits no helper or descriptor
bytes. For multi-file flat includes, supply the helper module at crate root:

```rust
mod __pbrs_shared_descriptors {
    include!(concat!(env!("OUT_DIR"), "/__pbrs_shared_descriptors.rs"));
}
```

Active sharing requires `include_file` to name a registry file at the output
root (for example, `registry.rs`); nested registry paths are rejected. The
helper file and module names are reserved in this mode; conflicting output
paths, root packages, or emitted root items fail generation. The separate `shared_pool=true` option
uses the bundled conformance pool and cannot be combined with active shared
descriptor-set generation. This option changes descriptor storage only; wire
formats, message APIs, JSON, and text behavior remain the same.

### Replace a child message

Use the generated setter to replace an entire child. When the previous
child is present, the setter can reuse its allocation. Replacement clears
the previous wire bytes and keeps the new child present even if it is empty.
Use the mutable accessor to edit a child in place.

When updating checked-in bindings, upgrade the generator and runtime together.
New lazy child setters call `LazyMsg::set_owned`. Code regenerated with
this change requires a runtime newer than `pbrs 0.2.4`. Existing generated
setters continue to work with the updated runtime.

### Parse large fixed-width arrays

If you already have a `Bytes` frame, use `parse_bytes`. A packed
fixed-width field can share its first run when it holds at least 32 KiB
and covers at least a quarter of the input. Reading or editing values
can still allocate. A retained slice can keep a larger backing buffer
alive. Use `parse(&frame)` for a private copy of the run when that
lifetime matters. [Compare time and memory](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fixed-shared/README.md).

Regenerated parsers use `append_fixed_span` and require a runtime newer
than `pbrs 0.2.4`. Older generated code still works on the new runtime.

### Append repeated values

For a message like [`Ids`](../../proto/codec_cases.proto) with
`repeated int64 ids = 1;`, call `push` for one ID or `extend` for a batch.
Both keep the values already in the message.

```rust
let mut message = Ids::new();
message.ids_mut().push(7);
let batch = [11, 13, 17];
message.ids_mut().extend(batch.iter().copied());
assert_eq!(message.ids().iter().collect::<Vec<_>>(), [7, 11, 13, 17]);

message.set_ids([2, 3]);
assert_eq!(message.ids().iter().collect::<Vec<_>>(), [2, 3]);
```

Use `set_ids` to replace the field. If you already have a slice, passing
`iter().copied()` lets the backing vector reserve enough space for the batch.
You can also pass a filtered iterator directly. It may need to grow the
buffer as it goes. See the [append comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/repeated-extend-20261212/README.md)
for the cost of fresh and parsed messages.

### Reuse or release a list of messages

If you plan to refill a populated `repeated Child children` field soon,
`batch.children_mut().clear()` keeps the space for the next batch.
After an unusually large batch, use `batch.set_children([])` to return
the list storage to the allocator. Both remove every child and leave
the other fields alone.

Try both with the bundled `ListValue` and the default `pbrs` features.

```rust
use pbrs::gencode::{ListValue, PbValue};

let mut list = ListValue::new();
list.values_mut().push(PbValue::new());
list.values_mut().clear();
assert!(list.values().is_empty());

list.values_mut().push(PbValue::new());
list.set_values([]);
assert!(list.values().is_empty());
```

Even a short list can reserve extra space when a large field follows it
on the wire. [See what each option keeps and what the next insert costs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/repeated-child-clear-20261214/README.md).

### Choose a type for negative numbers

Both `int64` and `sint64` give you `i64` in Rust. For a **new field** that
often holds small negative values, consider `sint64`. With a single `-1`
in a packed field numbered 1, the complete message takes three bytes
with `sint64` and twelve with `int64`. Two of those bytes are the tag
and length.

Keep the type of an existing field. [ZigZag encoding](https://protobuf.dev/programming-guides/encoding/#signed-integers)
maps `-1` to `1`, so an `int64` reader would see a positive value.
Use a new field number if you need to migrate.

### Edit a repeated number in place

Use `set` to replace an existing element. The index is zero-based.
Check the length first if the message came from another process.
An out-of-range index panics.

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

Finish your edits before calling `serialize()`. The first read or
edit of a parsed packed field can decode its values. Taking a mutable
view discards the saved encoding, even if you never call `set`.
Use `message.ids()` when you only need to read.

Serializing an unchanged message can reuse the packed field’s bytes.
Each call still creates an output buffer for the whole message. If
you need the same bytes twice, keep the result of the first call.

For a batch of `fixed32` values, the first write after replacing the field can
allocate a packed copy even if the output vector has enough capacity.
Calling `serialized_len()` can prepare that copy. When measuring a
producer, time the setter and the first write together. See the
[buffer reuse example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fixed-20261212/README.md#reuse-a-buffer-when-sending-several-messages).

### Compare packed floats by their bits

For a binary round trip, use `to_bits()` when a NaN payload or the sign
of zero matters. Numeric equality treats `0.0` and `-0.0` as equal,
and a NaN compares unequal even to itself.

This example uses the bundled `TestAllTypesProto3` message with the
default features. With your own `repeated float samples` field, use
`set_samples` and `samples` instead.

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

Use `f64::to_bits` for `double` fields. This check covers binary
protobuf. JSON spells all NaNs as `"NaN"` and loses the payload bits.

### Copy a repeated field

Use `copy_from` when another message already has the values you want.
It replaces the destination in order. An empty source clears the field.

When copying numbers in a loop, keep the destination message and call
`dest.ids_mut().copy_from(source.ids())` on each pass. The destination
can reuse its existing capacity, so there’s no need to clear it first.
Reading `source.ids()` for the first time can still allocate if the
source was parsed from packed bytes.

For example, given `message Packet { repeated bytes chunks = 1; }` and
the default generated bindings, copy two payloads like this.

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

The destination owns the copied bytes, so you can drop the parsed source
and its input buffer. For a single value you already own, pass the
`Vec<u8>` to `push` to transfer it directly. The default repeated-byte
`copy_from` example requires the unreleased runtime on `main`.

### Owned nested message fields

Choose storage for the work your application does after parsing:

| Workload | Starting choice | Cost to check |
|---|---|---|
| Read a few fields or forward an unchanged message | Default lazy storage | The first child access constructs that child; later traversal still has a cost. |
| Read or mutate most singular children | `owned_message_fields(true)` | Parsing constructs those children even if a particular call never reads them. |
| Alternate between sparse reads and complete traversal | Compare both with representative inputs | Parsing, allocation, full reads and re-encoding can favor different choices. |

For example, a proxy that forwards most requests untouched can start with
lazy storage. A handler that walks every node of a tree can start with owned
storage:

```rust
pbrs::codegen::Config::new()
    .owned_message_fields(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

This profile constructs singular nested messages during parsing. The default
is `false`: nested messages are validated first and constructed when accessed,
which can save work and memory when they stay unread. Newly generated lazy
getters reuse the initial validation result instead of validating descendants
again. Regenerate bindings to enable this path; older bindings retain their
checked fallback. Children remain deferred until accessed.

Both profiles keep message accessors, protobuf semantics, formats, validation
and recursion limits. They differ in allocation, partial reads, mutation and
encoding costs. The [benchmark results](../benchmarks.md) record both gains
and losses. Use the [codec benchmark commands](../benchmarks/running.md#message-codecs)
to compare the same input under both profiles, keeping parse-only, full-read
and encode timings separate. The lazy validation flag can increase each
child allocation by eight bytes; it does not construct the entire subtree on
the first getter.

**Do you need the original bytes?** Keep the input buffer if you need
byte-for-byte forwarding. A read-only getter can leave an unchanged lazy
child's bytes intact, including a [non-minimal field tag](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/bounded-tags-20261212/README.md#forwarding-a-lazy-child).
Editing that field writes a new tag. Other fields, including map entries,
can be re-encoded even when their values stay the same.

When comparing profiles, decode a fresh message for each first read. Walking
the same message twice measures the cache on the second pass. In an
eight-level example, the first walk with default storage requested 528 bytes
across six allocations. The second requested none. Including decode and
drop, a complete read took 387 ns of CPU by default, 132 ns with owned
children and 120 ns with Prost. Reading only the root favored the default
at 92 ns against 129 ns and 128 ns. These are single-host examples.
[Compare first and repeated reads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/codec-first-read-20261212/README.md)
or [check both profiles against Prost](../../tests/proof/owned_messages/README.md).

If your message contains repeated children, this setting only affects
singular fields inside the tree. For example, it can construct each record's
`Any` field during parsing. Your handler still has to unpack the bytes inside
each `Any`. With 100 records, the default decoded faster in all 12 pairs on
one host. Owned fields won all 12 when the handler also unpacked and read
every record. [Compare queries and Any payloads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/adoption-child-cost-20261212/README.md).

The option changes generated storage layout. Imported or extern-mapped child
types keep their own layout; generate those schemas with the same profile to
construct the complete tree during parsing. Owned children serialize from their
fields, so untouched child wire may be canonicalized instead of reused.
Its compact size cache leaves sizes at least `u32::MAX` uncached; serialization
still computes and returns their full `u64` sizes.
The plugin equivalent is `owned_message_fields=true`; there is no environment
variable for this option.

### Box selected nested fields

Use `boxed(path)` to construct selected singular child messages during parsing
while leaving other fields lazy:

```rust
pbrs::codegen::Config::new()
    .boxed(".example.Request.metadata")
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

A selected field uses owned `Option<Box<T>>` storage; its pbrs accessors stay
the same. This moves child construction into parsing and serializes from
fields instead of reusing untouched child wire. Measure parse, full-read and
allocation costs for the application workload.

For a ten-byte message with two occurrences of the same child, selecting
that field cut borrowed-slice parse CPU from 88 to 36 ns on one host. Prost
took 27 ns. Reading only the root of a depth-eight shared message took
110 ns with the default and 279 ns with the selected field. For applications
that forward unread messages, the default also retained 32,774 bytes of a
large child for segmented output. See the [selector, sample wires and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md).

Field shape matters, too. For an envelope parsed from a borrowed slice with
a present empty `meta` child beside a 64 KiB body, selecting only
`boxed=.cases.Envelope.meta` cut parse-and-read CPU from 3.06 to 1.94 µs.
Prost took 2.53 µs. When the metadata itself held a 32 KiB value and the
caller forwarded it unread, default segmented output retained 32,774 input
bytes. The boxed profile copied the value. Measure both the common read
path and any large forwarded fields before selecting a storage profile.
[Generated envelope, allocation counts and forwarding controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/native-self-parse-20261207/empty-child-backing/README.md)

Selectors use protobuf names: `.` selects all eligible fields, a qualified
prefix selects its descendants, and a relative suffix matches across
packages. A real oneof member uses `Parent.choice.child`; a synthetic
optional oneof uses the ordinary `Parent.child` path. Repeated and map fields
keep their storage, and group fields are already eagerly boxed. The global
`owned_message_fields(true)` profile already owns all singular children;
imported child types keep the profile with which they were generated.
The plugin equivalent is `boxed=.example.Request.metadata`. The
[selector and consumer controls](../../tests/proof/codegen_parity/README.md)
record the tested Prost comparisons.

### Message names, type URLs and enum prefixes

Enable `pbrs::Name` implementations when generating messages that will be
packed into `Any`:

```rust
pbrs::codegen::Config::new()
    .enable_type_names()
    .type_name_domain(["."], "types.example")
    .retain_enum_prefix()
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

Type names and prefix retention are independent, opt-in settings. Existing
`MessageName` implementations and `FULL_NAME` constants remain available
without either option. `retain_enum_prefix()` exposes `STATE_READY` as
`State::StateReady`, instead of the default `State::Ready`. Numeric values,
unknown values and protobuf spelling stay unchanged. Aliases remain available
with the same numeric values.

For `example.Outer.Inner`, `Name::NAME` is `"Inner"`, `Name::PACKAGE` is
`"example"`, and `Name::full_name()` returns `"example.Outer.Inner"`.
Without a matching domain rule, `Name::type_url()` returns
`"/example.Outer.Inner"`, matching Prost's generated default. The example
above produces `"types.example/example.Outer.Inner"`. Setting a domain does
not enable trait emission by itself.

Domain selectors use the protobuf name, before any Rust identifier changes.
Selection tries the exact fully-qualified name, suffixes, package or parent
prefixes, then `.`. For example, `.example.Outer.Inner` selects one message,
`Inner` matches a suffix, and `.example` matches that package. The first rule
for the selected matcher wins. Domains are used verbatim, including a trailing
slash. The plugin equivalents are:

```bash
--pbrs_opt=enable_type_names=true,retain_enum_prefix=true,type_name_domain=.=types.example
```

The shared runtime WKT types already implement `Name` with the
`type.googleapis.com` domain. Typed `Any` conversion uses the message's URL:

```rust
use pbrs::wkt::{Any, Timestamp};

let mut timestamp = Timestamp::new();
timestamp.set_seconds(42);
let packed = Any::from_msg(&timestamp)?;
let decoded = packed.to_msg::<Timestamp>()?;
assert_eq!(decoded, timestamp);
```

These helpers require the runtime's default-enabled `conformance` feature,
which provides `pbrs::wkt`. `to_msg` checks the full name after the final slash
and parses the payload; it accepts a different domain for the same type.
For the separate gRPC helper type, use
`pbrs_grpc::pb::Any::pack_with(T::type_url(), &message)`.

Imported and extern-mapped types keep their own trait implementations and
URLs. Generate imported types with `enable_type_names()` when their `Name`
implementation is needed; a rule in the importing configuration does not
change an external type's implementation.

### Basic Compilation

Compile your `.proto` files during the build:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

Then include the generated Rust file from your crate:

```rust
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/service.rs"));
}
```

### Read and write typed extensions

**On main, unreleased.** Version 0.2.4 supports `int32` here. Main supports
all ten integer types plus `bool`, `float` and `double`. Use `protoc` 35.1
and the same `pbrs` checkout for generation and runtime.

Start with a binary crate next to your `pure-protobuf` checkout. Add these
entries to its `Cargo.toml`.

```toml
[dependencies]
pbrs = { path = "../pure-protobuf" }

[build-dependencies]
pbrs = { path = "../pure-protobuf" }
```

Save [request.proto](typed-extensions/request.proto) as `proto/request.proto`.
It adds six fields to `demo.Request`. The sample rate defaults to `0.25`.
Use `has_extension` to tell whether the sender supplied it. The clock offset
uses `sint32` so small negative values stay compact. The `fixed32` bit flags
always use four bytes after the tag.

In `build.rs`, select each extension by its full protobuf name.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .typed_extension("demo.request_id")
        .typed_extension("demo.trace_enabled")
        .typed_extension("demo.sample_rate")
        .typed_extension("demo.latency_ms")
        .typed_extension("demo.clock_offset_ms")
        .typed_extension("demo.flags")
        .compile_protos(&["proto/request.proto"], &["proto"])?;
    Ok(())
}
```

In `src/main.rs`, use the generated constants to read, set and clear values.

```rust
mod pb {
    include!(concat!(env!("OUT_DIR"), "/request.rs"));
}

use pb::extensions::{CLOCK_OFFSET_MS, FLAGS, LATENCY_MS, REQUEST_ID, SAMPLE_RATE, TRACE_ENABLED};
use pbrs::{Parse, Serialize};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut request = pb::Request::new();
    assert!(!request.has_extension(&SAMPLE_RATE));
    assert_eq!(request.get_extension(&SAMPLE_RATE), 0.25_f32);
    assert!(request.get_extension(&LATENCY_MS).is_nan());

    request.set_extension(&REQUEST_ID, u64::MAX);
    request.set_extension(&TRACE_ENABLED, false);
    request.set_extension(&SAMPLE_RATE, 0.25);
    request.set_extension(&LATENCY_MS, 1.5);
    request.set_extension(&CLOCK_OFFSET_MS, -3);
    request.set_extension(&FLAGS, 0x8000_0001);
    let mut received = pb::Request::parse(&request.serialize()?)?;
    assert_eq!(received.get_extension(&REQUEST_ID), u64::MAX);
    assert!(received.has_extension(&SAMPLE_RATE));
    assert_eq!(received.get_extension(&LATENCY_MS), 1.5_f64);
    assert_eq!(received.get_extension(&CLOCK_OFFSET_MS), -3);
    assert_eq!(received.get_extension(&FLAGS), 0x8000_0001);
    assert!(received.has_extension(&TRACE_ENABLED));
    assert!(!received.get_extension(&TRACE_ENABLED));

    received.clear_extension(&TRACE_ENABLED);
    assert!(!received.has_extension(&TRACE_ENABLED));
    assert!(received.get_extension(&TRACE_ENABLED));
    Ok(())
}
```

Run `cargo run`. An explicitly set default is present after parsing.
Clearing the flag restores `true`. A sender can explicitly send NaN.
Use `has_extension` to check presence and `is_nan()` to test the value.
Use `to_bits()` to distinguish negative zero from positive zero.

The generated constant selects the wire encoding. Keep the declared protobuf
type when updating a schema. For example, `int32` and `sint32` both take
`i32` in Rust but interpret the same varint differently.

| Protobuf extension | Rust value |
| --- | --- |
| `int32`, `sint32`, `sfixed32` | `i32` |
| `int64`, `sint64`, `sfixed64` | `i64` |
| `uint32`, `fixed32` | `u32` |
| `uint64`, `fixed64` | `u64` |
| `bool`, `float`, `double` | `bool`, `f32`, `f64` respectively |

With the plugin, pass `--pbrs_opt=typed_extension=demo.request_id` and
repeat the option for each additional name. Select singular extensions
declared in the same Edition 2024 file as their owned message. Reads
scan stored unknown fields. The last record with the right field number
and wire type wins. Unselected fields pass through as unknowns. Selecting
an unsupported type or a cross-file host fails generation. See the
[Edition 2024 limits](../edition-2024.md#53-generated-code-extension-status).

For repeated values, [read and append a repeated extension](#read-and-append-a-repeated-extension) with the runtime descriptor pool.

### Generating from a checked descriptor set

Use a descriptor set when another build step already compiled the `.proto`
graph. Include imports when creating the descriptor:

```bash
protoc -I proto --include_imports --descriptor_set_out=proto/service.fds proto/service.proto
```

The application `build.rs` can then generate the same layout without `protoc`
on its `PATH`:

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

Use `.emit_kernel_stubs(true)` or `.emit_tonic_stubs(true)` instead of
`.stubs(Stubs::None)` when you need native or Tonic service code. Descriptor
targets are include-relative file names.

Important boundaries:

- Missing or malformed descriptors fail explicitly.
- The descriptor and available imported `.proto` sources trigger rebuilds.
- This generator path is `protoc`-free.
- In this checkout, a **cold** build of `pbrs-grpc` or `protobuf-tonic` is also
  `protoc`-free because both adapters use checked descriptor sets for their own
  build scripts.
- Published adapters from the older `0.1.0-alpha.2` and `0.1.0-alpha.3`
  releases onward (including `0.1.0`) are `protoc`-free too. The older
  `0.1.0-alpha.1` archives still require `protoc`.
- Creating or updating an application's descriptor set still requires a
  compiler in an earlier stage.
- Direct `.proto` compilation and the `protoc-gen-pbrs` plugin still require
  `protoc`.
- No full-profile Rust-only `.proto` frontend is approved. See the
  [candidate review](../rust-frontend.md) and the
  [support matrix](../../README.md#support-matrix).

---

## 2. Configuring Stub Flavours

By default, `pbrs::codegen::compile_protos` emits native `pbrs-grpc` stubs
(`Stubs::Kernel`). Use `pbrs::codegen::Config` when you want a different
stub shape:

```rust
use pbrs::codegen::{Config, Stubs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Config::new()
        // Default: native pbrs-grpc FooClient / FooServer stubs
        .emit_kernel_stubs(true)
        // Or for tonic services:
        // .emit_tonic_stubs(true)
        // Or messages only (no service stubs):
        // .stubs(Stubs::None)
        .compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

### Stub Generation Summary

Pick one stub mode per generated service surface:

| Flavour | Builder Setting | Generated Code | Target Stack |
|---|---|---|---|
| **Native Kernel** | `.emit_kernel_stubs(true)` (Default) | `Foo`, `FooServer`, `FooClient` | `pbrs-grpc` |
| **Tonic Adapter** | `.emit_tonic_stubs(true)` | Native async `Foo`, `FooServer`, `FooClient` stubs | `tonic` 0.14+ via `protobuf-tonic` |
| **Tonic-shaped Native** | `.tonic_compat(true)` | Tonic-shaped signatures over native clients/servers | `pbrs-grpc` |
| **Messages Only** | `.stubs(Stubs::None)` | Structs, enums, and WKT traits only | Core `pbrs` |

Generated tonic stubs also reference `http` and `tokio-stream` directly. A
consumer using `.emit_tonic_stubs(true)` needs those direct dependencies, along
with `tonic` and `protobuf-tonic`:

```toml
[dependencies]
pbrs = "0.2"
protobuf-tonic = "0.1"
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }
http = "1"
tokio-stream = "0.1"
```

---

## 3. Multi-File Protos and Dependency Handling

If a `.proto` file imports other local `.proto` files, point codegen at every
include root and decide whether imported non-Well-Known-Type definitions should
be emitted:

```rust
Config::new()
    .out_dir("src/gen")
    // Include all imported non-WKT definitions in the generated output
    .emit_deps(true)
    // Optional: disable emission of Well-Known Types if handled separately
    .no_wkt(false)
    .compile_protos(
        &["proto/main.proto"],
        &["proto", "vendor/shared_protos"],
    )?;
```

Alternatively, set `PURE_PROTOBUF_EMIT_DEPS=1` in the environment.

### Generated names and regeneration

The generator reserves companion `View` and `Mut` names and disambiguates
colliding flattened message names. Regenerating a schema with one of these
collisions can change its Rust identifiers. Refer to nested types through
their generated nesting modules rather than incidental flat implementation
aliases, whose names can change when the schema grows.

Framework types, traits and value constructors use qualified paths, including
absolute `::pbrs`, `::std` and `::core` paths. The
[namespace controls](../../tests/proof/namespace_symbols/README.md) cover
schema names that shadow those symbols and configured runtime aliases. User
`extern_path` mappings, attribute strings and documentation literals retain
their supplied paths and text.

For direct `impl_generated_message!` callers, a sixth `default_view` argument
adds a shared default view. The existing five-argument form still requires
the caller to implement the view's `Default` trait.

Singular message and group fields also have a `_view` method. If that method
collides with another field accessor, the generator gives the conflicting
field a numbered Rust suffix. Its protobuf name and wire number stay the same.
Maps, repeated fields and scalar fields have no such view method and keep
their existing accessors when no collision exists. The
[field-view consumers](../../tests/proof/field_views/README.md) check these
cases, raw keywords and previously renamed fields.

The repair does not cover two protobuf names that produce the same Rust
snake-case module name. The [generated-consumer controls](../../tests/proof/codegen_parity/README.md)
show the tested collisions, imported types and external mappings.

### Shared Google protobuf types

Multi-file requests share imported `google.protobuf` definitions by default.
For example, option schemas importing `google/protobuf/descriptor.proto` emit
the descriptor types once in `google/protobuf/descriptor.rs`. Include the
generated `mod.rs` at crate root to make the shared package paths available:

```rust
include!(concat!(env!("OUT_DIR"), "/mod.rs"));
```

A single input keeps its imported WKT definitions inside its own flat file,
so the earlier nested `pub mod pb { include!(...); }` pattern still works.
For multiple inputs, separate flat includes need the generated package paths;
use the root registry or generate each self-contained file separately.

To reuse the runtime's standard WKT bindings explicitly:

```rust
Config::new()
    .extern_path(".google.protobuf", "::pbrs::wkt")
    .compile_protos(&["proto/event.proto"], &["proto"])?;
```

This facade includes the standard Any, Timestamp, Duration, Struct/Value,
FieldMask, Empty and wrapper schemas, with owned and proxy types. It requires
the runtime `conformance` feature, enabled by default. A trimmed runtime must
enable that feature before using the facade. It does not provide tooling
schemas such as `descriptor.proto`: those mappings fail generation clearly.
Generate them in the default multi-file request or map a separately generated
module instead. Do not also request externally mapped `google.protobuf`
sources as generation targets; remove the target or its mapping.

### Descriptor sharing and lazy loading

Every generated file embeds the same `FILE_DESCRIPTOR_SET` bytes, so any
single file keeps compiling standalone via `include!`. Sharing happens at
runtime instead of in the emitted source:

- Each file's `generated_pool()` initializes on first reflection use, so
  binaries that never touch descriptors never parse them.
- `DescriptorPool::from_file_descriptor_set` can share a parsed pool across
  generated files with identical descriptor bytes. A cache collision
  requires a fresh parse. [Keep the pool](#read-and-edit-a-message-with-runtime-descriptors)
  when processing multiple messages.
- Sharing is invisible to callers: `register_message` and `register_enum`
  copy on write, malformed bytes still fail eagerly, and the `Debug` shape is
  unchanged.

No configuration is needed. The accessor-only profile
(`emit_reflection=false,emit_json=false,emit_text=false`) skips embedding
descriptor bytes entirely; see
[GN-03 evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/gn-03-descriptor-sharing.md) for measurements.

### Read and edit a message with runtime descriptors

Enable `reflect` to work with binary protobuf from a `FileDescriptorSet`.
It is on by default. If your application only needs binary messages and
runtime descriptors, this is enough.

```toml
[dependencies]
pbrs = { version = "0.2", default-features = false, features = ["reflect"] }
```

**Processing a stream of messages?** Load the descriptor set once and
resolve the message and field names before the loop. Pass the descriptor
and its original pool to `DynamicMessage::parse_with_pool`. This reuses
the compiled field table.

This example edits `example.Person.name` in each input
message. Use the generated `FILE_DESCRIPTOR_SET` or the output of
`protoc -I proto --include_imports --descriptor_set_out=person.fds proto/person.proto`.
[Person schema](../../proto/person.proto)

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

**What does the pool keep?** The process can retain up to 64 descriptor
sets, including the original bytes, for its lifetime. An exact match can
reuse a parsed pool. A different schema that maps to an occupied slot
must be parsed again each time. Keep a pool handle for each active schema
so performance does not depend on a cache hit. The total memory used
depends on the size and content of those schemas.

`DynamicMessage::parse_with` also accepts a standalone descriptor and prepares
its field table on each call. For a hand-built schema, `register_message`
returns a descriptor owned by that pool. Applications that reload schemas can
keep the prior pool with its descriptors for in-flight work while a cloned
pool receives new registrations.

An [independent Rust consumer](../../tests/proof/prost_parity/tests/reflection.rs)
loads one descriptor set into pbrs and `prost-reflect`, edits a string in
both directions, clears an explicitly present zero and checks that an unknown
varint retains its number and value across both serializers.

### Read and append a repeated extension

For repeated fields, use `DynamicMessage::get_repeated`. The singular
`get_extension` method on a message returns no value for a list. You can
look up the host and field together with `DescriptorPool::get_extension`.

For example, [Google’s Edition 2024 test schema](../../vendor/google/rust/test/extensions.proto)
defines a repeated `int32` extension at tag 801. Create the descriptor set
with `protoc` 35.1 from the repository root.

```sh
protoc -Ivendor/google --descriptor_set_out=extensions.fds rust/test/extensions.proto
```

This example appends a reading after all the values on the wire, including
when the sender mixed packed and expanded records. Pass an empty slice as
`wire` to start a new message.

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

Load `extensions.fds` once with `DescriptorPool::from_file_descriptor_set`
and wrap the pool in `Arc::new` as in the previous example. Keep the output
vector across calls. `encode` appends to the buffer, so `clear` starts a
new message while retaining capacity. To remove all readings, use
`message.clear_extension(field.number)`. Choose the `Value` variant that
matches your schema. `push` accepts any variant.

[Run the example against C++ and Python upb](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/reflection-packed-20261213/README.md#check-the-repeated-extension).
Generated `typed_extension` selections still require singular fields.

### Which Value should I push?

Use the protobuf type from the descriptor, even when two types have the
same width. For example, append a `fixed32` with
`message.push(field.number, Value::Uint32(42))`.

| Protobuf field | Rust value |
| --- | --- |
| `fixed32`, `uint32` | `Value::Uint32(u32)` |
| `fixed64`, `uint64` | `Value::Uint64(u64)` |
| `sfixed32`, `int32`, `sint32` | `Value::Int32(i32)` |
| `sfixed64`, `int64`, `sint64` | `Value::Int64(i64)` |
| `float`, `double` | `Value::Float(f32)`, `Value::Double(f64)` |
| `bool` | `Value::Bool(bool)` |
| `enum` | `Value::Enum(i32)` with the numeric value |

For a packed field, `push` can store a mismatched value in the list.
The writer skips it when sizing and encoding the payload. If no value
matches, the whole packed field is omitted. Check the descriptor before
appending values from an untyped source.

### Find the source of a field

For an editor, schema browser or documentation generator, ask `protoc` to
include source locations. For binary parsing alone you can omit
`--include_source_info` and keep the descriptor set smaller.

```sh
protoc -I proto --include_imports --include_source_info \
  --descriptor_set_out=person-source.fds proto/person.proto
```

With the same `reflect` feature as above, this example finds the declaration
of `example.Person.name` in the [sample schema](../../proto/person.proto).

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

A single-line span contains the zero-based line, start column and end
column. A multiline span also includes the ending line before the end
column. An empty span means the location is unavailable.

For the original locations in order, use `pool.get_file("person.proto")`
and `file.source_code_info()`. Multiple locations can share a path.
`find_location` returns the first one. A reflected declaration combines
the available comments for that path and can inherit comments from its
name while keeping the declaration's span.

---

## 4. Standalone CLI Plugin (`protoc-gen-pbrs`)

Use the standalone plugin when your build already calls `protoc` directly.

### Installation

Install the plugin binary from this repository:

```bash
cargo install --path . --bin protoc-gen-pbrs
```

### Invocation

Put `protoc-gen-pbrs` on your `$PATH`, then pass `--pbrs_out` and
`--pbrs_opt` to `protoc`:

```bash
protoc \
  --pbrs_out=./gen \
  --pbrs_opt=stubs=kernel,emit_deps=true \
  --proto_path=./proto \
  ./proto/service.proto
```

Supported `--pbrs_opt` options:

- `stubs=kernel`: Emit native `pbrs-grpc` stubs.
- `stubs=tonic`: Emit `tonic` stubs.
- `stubs=none`: Emit messages only.
- `emit_deps=true`: Emit imported non-WKT definitions.
- `owned_message_fields=true`: Construct singular nested messages during parsing.
- `boxed=.pkg.Parent.child`: Construct selected singular child messages during parsing.
- `bytes=.pkg.Parent.payload`: Select shared byte storage; see [selected bytes](bytes.md).
- `safe_message_defaults=true`: Emit field defaults for consumers that forbid generated unsafe code.
- `no_wkt=true`: Suppress Well-Known Types emission.

---

## Parity with tonic-build and prost-build

`pbrs::codegen::Config` follows the `prost-build`/`tonic-build` builder shape
where it applies to pbrs's message model and native transport. Single-file
defaults preserve standalone inclusion. Multi-file default WKT ownership
follows the sharing rule above; explicit external mappings remain available.

| tonic-build / prost-build option | pbrs equivalent | Status |
|---|---|---|
| `out_dir` | `Config::out_dir` | Supported. |
| `compile_protos(protos, includes)` | `Config::compile_protos` / `codegen::compile_protos` | Supported; invokes `protoc` and tracks imports. |
| Descriptor input / `compile_fds` | `Config::compile_descriptor_set` | Supported; no `protoc` needed when the descriptor set is checked in. |
| `file_descriptor_set_path` | `Config::file_descriptor_set_path` | Supported; writes the compiled descriptor bytes. |
| `protoc_arg` | `Config::protoc_arg` | Supported for direct `.proto` compilation. |
| `emit_rerun_if_changed` | `Config::emit_rerun_if_changed` | Supported; defaults on. |
| Shared embedded metadata | `Config::shared_descriptor_set` / `--pbrs_opt=shared_descriptor_set=true` | Opt-in for reflective multi-file output using its crate-root registry; defaults off. |
| Alloc-only native output | `Config::alloc_only(true)` / `--pbrs_opt=alloc_only=true` | Explicit native binary profile with core/alloc paths; see [setup and limits](alloc-only.md). |
| `include_file` | `Config::include_file` | Supported; defaults to `mod.rs`. |
| `extern_path` | `Config::extern_path` / `--pbrs_opt=extern_path=.pkg=crate::pkg` | Supported with longest-prefix matching. |
| `compile_well_known_types` | `Config::compile_well_known_types`; inverse of `Config::no_wkt` | Supported. Default is to generate pbrs WKTs. |
| `disable_comments(paths)` | `Config::disable_comments_for(paths)` / `--pbrs_opt=disable_comments_for=.pkg.Type` | Selective source-comment suppression; the existing `disable_comments(bool)` remains the global switch. |
| `skip_debug(paths)` | `Config::skip_debug_for(paths)` / `--pbrs_opt=skip_debug_for=.pkg.Type` | Suppresses generated `Debug` implementations on matching messages and enums. The existing `skip_debug(bool)` switches off message derives globally. |
| `service_generator` | Built-in stub modes | Arbitrary generator callbacks and their lifecycle hooks are unavailable. |
| `default_package_filename` | Input-file-based names for package-less schemas | No filename override. Package-less schemas are supported. |
| `format(bool)` | Ordinary generated source | No optional formatting control. |
| `type_attribute` | `Config::type_attribute` / `--pbrs_opt=type_attribute=.pkg.Type=#[...]` | Supports global, fully qualified prefix, and relative suffix selectors. |
| `message_attribute` | `Config::message_attribute` | Supports the same selectors for messages. |
| `enum_attribute` | `Config::enum_attribute` | Supports the same selectors for enums. |
| `field_attribute` | `Config::field_attribute` | Supports the same selectors for generated field storage. |
| `boxed` | `Config::boxed` / `--pbrs_opt=boxed=.pkg.Parent.child` | Selects eager singular message storage; repeated and map fields are unchanged. See [selected fields](#box-selected-nested-fields). |
| `bytes` | `Config::bytes(paths)` / `--pbrs_opt=bytes=.pkg.Parent.payload` | Selects `ProtoBytes` storage and adds shared getters. Borrowed singular getters remain `&[u8]`; see [selectors and lifetimes](bytes.md). |
| `btree_map` | `Config::btree_map(paths)` / `--pbrs_opt=btree_map=.pkg.Parent.lookup` | Selects unique ordered `TreeMap` storage; see [selectors and ancestor regeneration](maps.md). |
| `build_client` | `Config::build_client` / `--pbrs_opt=build_client=false` | Supported for native and Tonic adapter stubs. |
| `build_server` | `Config::build_server` / `--pbrs_opt=build_server=false` | Supported for native and Tonic adapter stubs. |
| `client_attribute` | `Config::client_attribute` | Supported on generated client structs, keyed by service full name. |
| `server_attribute` | `Config::server_attribute` | Supported on generated server structs, keyed by service full name. |
| `client_mod_attribute` | `Config::client_mod_attribute` | Accepted as an alias for `client_attribute`; pbrs does not generate separate client modules. |
| `server_mod_attribute` | `Config::server_mod_attribute` | Accepted as an alias for `server_attribute`; pbrs does not generate separate server modules. |
| `generate_default_stubs` | `Config::generate_default_stubs` | Supported for native stubs; defaults on and returns `UNIMPLEMENTED`. |
| `use_arc_self` | `Config::use_arc_self` | Supported for native service trait receivers. |
| `codec_path` | `Config::codec_path` | Supported for Tonic adapter stubs; defaults to `protobuf_tonic::ProtobufCodec`. |
| Tonic-shaped native mode | `Config::tonic_compat(true)` / `--pbrs_opt=stubs=compat` | Supported; mirrors Tonic handler/client signatures over `pbrs-grpc`. |
| `build_transport` | Not generated by pbrs | Not applicable. Native `pbrs-grpc` clients use `Channel` dialers; Tonic transport users keep Tonic's own builders. |
| Client/server proto-path customization | Generated full gRPC paths from descriptors | Not yet exposed as a separate override; use descriptor/package/method names as source of truth. |

Use `disable_comments_for([".pkg.Internal", "Public.note"])` to suppress source
comments by qualified prefix or relative suffix; `.` selects everything. Each
call replaces the list, and an empty list resets selection. The global
`disable_comments(true)` overrides selectors; false leaves their effect active.
Synthetic API documentation and explicit user attributes stay unchanged. Input
descriptors must contain comments: enable `include_source_info(true)` when
compiling `.proto` files. The [consumer proof](../../tests/proof/comment_selectors/README.md)
compares 15 compiled consumers with Prost; RPC checks cover generated source
in three modes.

The per-type option is available on `main` after the `pbrs 0.2.2` tag.
Use `skip_debug_for([".pkg.Internal", "Status"])` to replace the list of types
whose generated `Debug` implementation is suppressed. An empty list resets it.
Matching uses protobuf names, including qualified prefixes, relative suffixes,
and `.` for all messages and enums. The plugin accepts repeated
`skip_debug_for=path` options. Native `Message: Debug` requires a custom
`Debug` implementation on each selected message, including when using the
global `skip_debug(true)` switch. Provide `Debug` on a selected enum if another
type's derived implementation needs it, for example, your own struct with
a field of that enum type. Prost checks a generated oneof enum against its parent message path.
Native pbrs oneofs use separate fields on the message and have no oneof enum to
select.

Attribute selectors use protobuf names, before Rust identifier conversion.
`.` matches every item, `.pkg.Msg` matches that fully qualified name and its
descendants, and `Msg.field` matches that suffix in any package. Components
must match in full: `field` does not match `other_field`. Within each option,
matching attributes are emitted in the order supplied. Field attributes apply
to pbrs's private storage fields, including fields placed in a cold storage
struct; pbrs does not expose Prost's public field layout. A oneof's members
are separate storage fields; pbrs does not generate Prost's oneof-group field
or enum, so select a member by its protobuf field name.

The Rust builder accepts commas in attributes, such as
`#[allow(dead_code, unused_variables)]`. Plugin parameters use commas as
separators. To pass an attribute containing a comma through `--pbrs_opt`, use
`<option>_hex=<path-hex>=<attribute-hex>`, where each value is UTF-8 encoded
as hexadecimal. For example, `type_attribute_hex=2e=235b646f63203d2022cebb2c20e99baa225d`
applies `#[doc = "λ, 雪"]` to all types. The same form works for message,
enum, field, client and server attribute options.

---

<a id="manual-service"></a>
## 5. Writing a Service Without Codegen

For custom routing, implement `Service` directly and dispatch through `Rpc`.
The example reuses bundled protobuf messages but writes the service dispatch
by hand. Message types must implement `CodecMessage`; a plain `Vec<u8>` is
not automatically a protobuf message.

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
