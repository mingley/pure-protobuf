# Selected byte storage

Use `Config::bytes(paths)` (added in `pbrs` `0.2.1`) to store selected protobuf
`bytes` fields as `ProtoBytes`, backed by immutable `bytes::Bytes`.

[Choose when to share the input](#should-i-select-this-field) or
try this example in a binary crate with `protoc` on your path.
Add `pbrs` to both dependency sections in `Cargo.toml`.

```toml
[dependencies]
pbrs = "0.2"
bytes = "1"

[build-dependencies]
pbrs = "0.2"
```

Define a message in `proto/blob.proto`.

```proto
syntax = "proto3";
package example;
message Blob { bytes payload = 1; }
```

Select the field in `build.rs`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .bytes([".example.Blob.payload"])
        .compile_protos(&["proto/blob.proto"], &["proto"])?;
    Ok(())
}
```

The singular getter `payload()` still returns `&[u8]`, borrowing the message.
`payload_shared()` returns an owned `ProtoBytes`; `as_shared()` returns an
owned `bytes::Bytes`. Both shared handles can outlive the message. Save
the following as `src/main.rs` and run `cargo run`.

```rust
use pbrs::Parse;
include!(concat!(env!("OUT_DIR"), "/mod.rs"));

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let wire = bytes::Bytes::from_static(b"\x0a\x03abc");
    let message = example::Blob::parse_bytes(wire)?;
    let payload: pbrs::ProtoBytes = message.payload_shared();
    let shared: bytes::Bytes = payload.as_shared();
    drop(message);
    assert_eq!(shared.as_ref(), b"abc");
    Ok(())
}
```

## Selectors and getters

`.` selects all bytes fields. Leading-dot selectors match qualified prefixes;
relative selectors such as `Blob.payload` match suffixes. Matching uses whole
name components; `*` is literal. Each `bytes()` call replaces the previous
selection; an empty iterator clears it.

| Field | Selector |
|---|---|
| Ordinary, optional or repeated `payload` | `.example.Blob.payload` |
| `payload` in a real oneof | `.example.Blob.payload`, without the oneof name |
| A map's bytes values | `.example.Blob.value`, using the synthetic `value` name |

The plugin equivalent is `--pbrs_opt=bytes=.example.Blob.payload`.
Presence fields add `payload_shared_opt() -> Option<ProtoBytes>` to distinguish
absence from an empty value. Repeated and map shared getters take an index or
key and return `Option<ProtoBytes>`. Occupied helper names gain numbered
suffixes. Selected repeated/map storage uses `ProtoBytes` elements.

`new()` and `Default` initialize selected storage correctly without a separate
option. Choose `safe_message_defaults(true)` separately when generated
bindings must forbid unsafe code.

## Should I select this field?

For a singular `bytes` field on a message you generate, start with how
long the value will live.

| Your use case | What to do |
| --- | --- |
| Read a payload while handling a request | Borrow `message.payload()`. Both configurations support this. |
| Forward a payload from `parse_bytes` without copying it | Select that field in `build.rs` and pass `message.payload_shared().as_shared()` to the next owner. |
| Keep a small value after dropping a large input | Copy just the value with `message.payload().to_vec()`, then drop the message and any other shared handles. |

For an ordinary singular field, `parse_bytes` shares payloads of 4,096
bytes or more by default and copies shorter ones.
Selecting the field shares even a one-byte payload. An empty field keeps
no input. `parse(&[u8])` has to own the data it keeps in either mode.

**Check the size of the original buffer.** A `Bytes` slice can be a
small view of a larger allocation. In a [generated example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-byte-sibling-20261214/README.md#what-stays-alive),
a 1,025-byte message holds one packed ID and a 1,019-byte payload. With
the default parser the original buffer can be released immediately.
Selecting the payload keeps the entire buffer alive, even when the
message was sliced from a 64 KiB allocation. Other fields can share the
input independently, including [packed IDs](../benchmarks.md#when-does-a-packed-field-keep-the-input).

## Input lifetime and costs

Moving a `Vec<u8>` or `Bytes` into a setter transfers ownership. Passing a
borrowed slice copies it. A shared getter clones the buffer handle. If
you already have a `ProtoBytes`, `into_vec()` makes an independent copy.

Generate parent and child types with matching `bytes` selections. An
older or unconfigured eager repeated or map parent can still copy child
payloads when you regenerate only the child.

Without reflection, complex nested/imported schemas outside the typed-format
subset omit JSON/text methods. Map removal still reveals older parsed
duplicates; selected storage leaves that behavior unchanged. The
[consumer controls](../../tests/proof/codegen_parity/bytes.md) record these
limits and ownership checks.
