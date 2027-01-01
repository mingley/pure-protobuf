# Storage for Google-generated Rust messages

Use this experimental runtime when you need Google's Rust message API.
For a new schema the [native generator](../guides/codegen.md) emits Rust
structs and a separate parser. See [setup and conformance](../upb.md)
for the supported versions, build step and current limitations.

## Compatibility boundary

The [runtime](../../src/runtime.rs) implements the interface used by
`protoc --rust_out` with `kernel=upb`. The Rust compiler checks those calls
but cannot infer lifetimes from generated raw pointers. A
[build step](../../src/codegen/rust_out.rs) ties mutable reborrows to their
receiver. It also lets an owned message replace its arena on
`clear_and_parse`. A borrowed child must keep its address in the parent.

The compatibility tests exercise generated calls and wire behavior.
Rust owns the storage. C upb pointers, struct layouts and allocator
callbacks cannot be used interchangeably with this runtime. The original
[design proposal](https://github.com/mingley/pure-protobuf/blob/ce06c7f649417833143bd3146c95f020b5094902/docs/decisions/upb-kernel.md)
considered copying C field offsets into Rust. The current implementation
uses typed slots so the same field operations can handle inline values
and arena-owned children.

## What happens to a message

1. The [MiniTable](../../src/runtime/mini_table.rs) describes field numbers,
   types, presence and links to child types. The [decoder](../../src/runtime/decode.rs)
   uses the linked table for both common tags and the general wire path.
   Unknown fields survive a round trip. Extension interpretation depends
   on the supplied registry.
2. Small messages and short strings use [inline storage](../../src/runtime/layout.rs).
   The [arena](../../src/runtime/arena.rs) keeps addresses stable as child
   lists grow or move between owners. A generated view borrows from that
   owner. Review [pointer and ownership invariants](../unsafe-invariants.md#2-google-generated-runtime)
   before changing the representation.
3. Repeated strings and bytes can share a [byte buffer](../../src/runtime/byte_run.rs).
   [Maps](../../src/runtime/map.rs) retain the last value for each key.
   Small maps use a linear scan. Larger maps use a keyed index into the
   entries. The first edit or raw slot access can allocate mutable storage.
4. The [encoder](../../src/runtime/encode.rs) writes into a vector and
   widens length prefixes when a nested payload outgrows the reserved
   space. `serialized_len()` also works independently. After editing a
   child, test both operations against a fresh parse.

## The second kernel

The typed slots above cost time: each access finds out what a slot holds. The
[second kernel](../../src/kernel/mod.rs) stores each field at an offset that is
known when the program is compiled. It is off until the `fixed-kernel` feature
[turns it on](../upb.md#try-the-next-kernel).

- **Layout.** [`prepare_rust_out`](../../src/codegen/rust_out_layout.rs) writes a
  table for each message into the bindings. A getter reads one bit for presence
  and one value.
- **Memory.** A message and its children, strings and lists share one
  [block](../../src/kernel/block.rs) that grows in chunks. Clones share the block
  until one of them changes. A message that is mostly garbage is copied to a new
  block at the next change.
- **Tiny messages.** An [owner](../../src/kernel/owned.rs) keeps checked input of up
  to 16 bytes and builds the message on the first look. Types whose tiny
  messages are mostly read are built at once.
- **Input.** A parsed string points into a copy of the input. `parse_bytes` keeps
  the caller's buffer instead from 16 KiB on. Below that a copy is cheap, and a
  small message would hold all of a large network buffer.
- **Large values.** A message keeps an owned `Vec`, `String` or unique `Bytes`
  of 2 KiB or more that a setter gets, and copies smaller ones. `take_from`
  [shares the block](../../src/kernel/take.rs) of a whole message from 1 KiB on.
- **Generated code.** The [facade](../../src/facade/mod.rs) gives the kernel the
  interface that protoc's output calls. It lists the names for hand-made tables
  that only the default kernel has.

The default kernel stays until the second one has been used in real programs.
Keeping both means two sets of unsafe code, so one of them should go then.

## How to evaluate a change

Run `cargo test --locked -p pbrs --test upb_kernel` for the
[component tests](../../tests/upb_kernel.rs) and
`bash scripts/test-rust-out-shared.sh` for generated consumers. Run
`bash scripts/conformance.sh --testee rust-out-formats` for binary, JSON
and text. Repeat the last two for the second kernel, with
`--features fixed-kernel` and `--fixed-kernel`. Its own tests run with
`cargo test -p pbrs --features fixed-kernel --lib`. Check the binary-only handlers separately when changing
extensions. A pass with the formats adapter does not cover those handlers.

[Compare](../benchmark-contract.md#product-performance-targets) the same
input, output and owner lifetime against C upb and Google's Rust wrapper
separately. Include full access, the first edit and destruction. A saving
during parse can move the work to one of those operations.
