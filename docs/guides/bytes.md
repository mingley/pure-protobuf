# Share large bytes fields

Keep a `bytes` payload after its message is gone, without copying it. You choose
the fields when you generate, and they gain a getter that returns an owned,
shared buffer.

**On this page**

- [Decide if you need it](#decide-if-you-need-it)
- [Select a field](#select-a-field)
- [Selectors and getters](#selectors-and-getters)
- [What keeps the input in memory](#what-keeps-the-input-in-memory)

<a id="should-i-select-this-field"></a>

## Decide if you need it

| You want to | What to do |
| --- | --- |
| Read a payload while you hold the message | Nothing. `payload()` borrows it. |
| Pass a payload on after the message is dropped | Select the field and call `payload_shared()`. |
| Keep a small value from a large input | Do not select it. Copy it with `payload().to_vec()`. |

## Select a field

Add `pbrs` and `bytes` to `Cargo.toml`.

```toml
[dependencies]
pbrs = "0.3"
bytes = "1"

[build-dependencies]
pbrs = "0.3"
```

Save this schema as `proto/blob.proto`.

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

Parse from a `Bytes` buffer, take the payload and drop the message.

```rust
use pbrs::Parse;
include!(concat!(env!("OUT_DIR"), "/mod.rs"));

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let wire = bytes::Bytes::from_static(b"\x0a\x03abc");
    let message = example::Blob::parse_bytes(wire)?;
    let payload: bytes::Bytes = message.payload_shared().as_shared();
    drop(message);
    assert_eq!(payload.as_ref(), b"abc");
    Ok(())
}
```

`payload_shared()` returns a `pbrs::ProtoBytes`. `as_shared()` turns it into a
`bytes::Bytes`. Both only raise a reference count. Selecting a field does not
change `payload()`, which still returns `&[u8]`.

Use `parse_bytes`. `parse(&[u8])` only borrows its input, so it always copies
what the message keeps.

## Selectors and getters

Each call to `bytes()` replaces the previous selection. The plugin option is
`--pbrs_opt=bytes=.example.Blob.payload`. Selectors follow the
[common rules](codegen.md#selectors-and-attributes), and `.` selects every
`bytes` field.

| Field | Selector | Shared getter |
| --- | --- | --- |
| Single | `.example.Blob.payload` | `payload_shared()` |
| With presence | The same | Also `payload_shared_opt()` |
| Repeated | The same | `payload_shared(index)`, returns an `Option` |
| Member of a oneof | The same, without the oneof name | As for a field with presence |
| Map values | `.example.Blob.value` | `payload_shared(key)`, returns an `Option` |

For map values, the selector ends in the word `value`, not in the name of the
map. If a getter name is already taken, it gets a number as a suffix.

<a id="input-lifetime-and-costs"></a>

## What keeps the input in memory

A shared payload is a window into the buffer you parsed. As long as it lives,
the **whole buffer** stays in memory.

| | Not selected | Selected |
| --- | --- | --- |
| Payload under 4,096 bytes | Copied | Shares the input |
| Payload of 4,096 bytes or more | Shares the input | Shares the input |
| Empty payload | Keeps nothing | Keeps nothing |

Selecting a small field can therefore cost memory. In
[one test](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-byte-sibling-20261214/README.md#what-stays-alive),
a 1,019-byte payload kept a 64 KiB allocation alive. Without the selection, the
buffer could be freed at once.

Other fields decide on their own. A large string or packed list can keep the
same input, even if you select no `bytes` field.

Setters follow the usual Rust rule. A `Vec<u8>` or `Bytes` moves into the
message, and a borrowed slice is copied.

## Limits

- Generate parent and child messages with the same `bytes` settings. A parent
  from an older or different build can still copy the payload of a child.
- If you turn off reflection, some complex messages lose their JSON and text
  methods.

The [ownership tests](../../tests/proof/codegen_parity/bytes.md) compare the
selectors with Prost and check when buffers are released.

## Next steps

- [Use generated messages](messages.md#numbers-strings-and-bytes) for the
  ordinary bytes accessors.
- [Follow large payloads through gRPC](../zero-copy.md).
- [Set memory limits for a service](../resource-budgets.md).
