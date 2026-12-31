# Runtime design

This page explains how a generated pbrs message stores its fields, and what
parsing, reading and writing cost. Read it before you change the generator or
the storage types, or when you want to know why a small field can keep a large
buffer alive.

The short version:

- A message is an ordinary Rust struct with one field per schema field.
- Parsing checks the whole input first. Some fields are only built when you read them.
- Writing computes sizes once and caches them. Native gRPC can send large
  `bytes` fields without copying them.

Everything here applies to messages from `protoc-gen-pbrs` or a build script.
Google's `--rust_out` bindings use separate storage, described
[at the end](#api-and-compatibility-boundaries).

**On this page:** [Storage](#storage-and-defaults) ·
[Parsing](#parsing-and-buffer-ownership) · [Writing](#encoding-and-maps) ·
[Maps](#maps) · [Compatibility](#api-and-compatibility-boundaries)

## Storage and defaults

Empty repeated fields and maps take no heap memory. The [generator](../src/codegen/storage.rs)
picks a layout from the types and number of fields. Renaming a field does not
change the layout.

- For messages with one to four simple scalars and at least three other
  fields, the other fields share an optional box. This keeps scalar-only
  messages small. MessageSet skips this rule.
- Otherwise, six or more eligible fields share an optional box. These are
  repeated scalars except packed fixed-width runs, and lazy well-known
  messages. Strings, bytes, maps and repeated messages stay on the parent.
- Smaller layouts keep all fields on the parent.

A default message is all zero bytes. An optional bool uses `OptBool`, where zero
means unset, because Rust's `Option<bool>` does not promise that. The
[unsafe invariants](unsafe-invariants.md) list what each field type must
guarantee.

`src/testdata.rs` holds handwritten benchmark types, which are laid out
differently. For example, its `Person` keeps up to four tags or scores inline.
Keep their results apart from results for generated messages.

## Parsing and buffer ownership

`Parse::parse(&[u8])` borrows its input, so any field that needs those bytes
later gets a copy. Fields of one message can share a single copy.
`Parse::parse_bytes(Bytes)` lets fields share your reference-counted buffer
instead. Both return an owned message. A `FooView` borrows from that message. It
is not a view of the raw input.

| Field shape | Storage and work |
|---|---|
| Scalars | Decode into the struct. A message with only scalars allocates nothing for them. |
| Strings up to 23 bytes | The parser stores the bytes inline. |
| Longer strings | Reuse a wire window or copy the payload to limit retention. A checked string near the end of a frame can still fit inline, up to 30 bytes on a 64-bit target or 26 on a 32-bit target. |
| `bytes` | Fields of at least 4 KiB can share a `parse_bytes` buffer. Smaller fields copy into their own storage to avoid retaining a large frame. |
| Packed varints | Check the payload now and decode it on first read. Payloads of up to 46 bytes on a 64-bit target stay inside the field. Encoding writes the shortest form of each number. |
| Packed fixed-width scalars | Usually keep the payload. On little-endian targets a read then borrows aligned bytes without decoding them. |
| Nested messages | Check the nested bytes now and build the struct on first read. Reading a child can also build its own children of up to 512 bytes in the same pass. |

Parsing fails on bad lengths, bad varints, too much nesting, and invalid UTF-8
where the schema requires it. It checks all of this before it returns, so a
later read of a field cannot fail.

See [zero-copy paths](zero-copy.md) for what this means over gRPC, and
[memory limits](resource-budgets.md) for how long a buffer can stay alive.

Each generated message has its own parser, called `merge_inner`. The table-driven
parser in `src/table.rs` serves `DynamicMessage` only. A
[decision record](decisions/table-driven-parse.md) proposes tables for wide
generated messages, which is not implemented.

## Encoding and maps

Each message caches its encoded size in a `CachedSize`. The cache does not
affect equality. Setters, mutable accessors, clear and merge reset it, and the
next size query or write computes it again. A message with no fields has no cache.

Packed fixed-width fields have a separate [payload cache](../src/packed.rs).
A single validated wire run can be forwarded without reading each word.
A mutable view invalidates the saved bytes even when the caller writes back
the same value. The next size query or write can allocate another buffer
for the packed payload, even with a preallocated output vector. If you
already inspect the values, [skip redundant mutations](benchmarks.md#protobuf-and-code-generation).

Native gRPC without compression can send a shared `bytes` field of at least
32 KiB as its own segment instead of copying it. The [zero-copy guide](zero-copy.md)
gives the conditions.

Generated messages write known fields in ascending field-number order.
The [writer generator](../src/codegen/parse.rs) checks once for the
optional storage holding less common fields. Both branches preserve
numeric order, including the selected member of each `oneof`. Unknown
fields follow in capture order. [The downstream test](../tests/pbrs_build.rs)
checks both branches and a transition back to empty lists.

This is a property of the generated writer. Protobuf [does not prescribe
a canonical encoding](https://protobuf.dev/programming-guides/serialization-not-canonical/).
See [migrating byte-keyed data](guides/migration.md#serialized-byte-order)
for a case where Prost writes the same values in a different order.

## Maps

A map stores its entries in a vector, in the order they arrived. When a key
repeats, the last entry wins. Removing a key from a large map moves the last
entry into the gap, so do not rely on the order. Maps under 16 entries are scanned. Larger maps build a hash index of
unique keys on first use. `insert` and `remove` keep the index up to date, and
any other change drops it. The hash is keyed, because map keys can come from an
untrusted peer. The Google kernel has its own map storage.

## API and compatibility boundaries

Generated accessors follow the Google Rust application model: nested getters
return a view of the value or a default instance, presence uses `has_` and
`*_opt`, open enums retain unknown integer values, and `proto!` supports
construction and spread syntax. The exact tested surface and exclusions are
in [codegen compatibility](codegen-compatibility.md).

Google's `protoc --rust_out` bindings with `kernel=upb` use `src/runtime/`
instead of these structs. That experimental path provides the tables and arena
that Google's code expects. It has its own compatibility tests for enums,
unknown fields, equality, debug output and extensions.

## Next steps

- [Architecture](architecture.md): find the code for each step
- [Zero-copy for large payloads](zero-copy.md): when a buffer is shared
- [Google-generated Rust bindings](upb.md) and the [kernel design](decisions/upb-kernel.md)
- [Codegen compatibility](codegen-compatibility.md): the tested API and its gaps
