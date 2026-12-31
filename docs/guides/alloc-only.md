# Use messages on bare-metal targets

Generate binary protobuf messages for firmware without the standard library.
Only `core`, `alloc` and a heap allocator are needed at runtime.

**Before you start**

- The tested target is `thumbv7em-none-eabi`. A test build compiles for it, but
  nothing has run on a device. Other targets are untested.
- The target needs a heap allocator, 32-bit atomics and pointer
  compare-and-swap. Your firmware supplies the allocator and the startup code.
- You get binary messages only. gRPC, reflection, JSON, text format and
  Google-generated bindings need the standard library.

## Set up Cargo

The generator runs on your computer with `std`. The runtime runs on the target
without it. Use Cargo resolver 2 or later to keep their features apart. In a
workspace, set the resolver in the workspace root.

```toml
[package]
name = "firmware-messages"
version = "0.1.0"
edition = "2021"
resolver = "2"

[dependencies]
pbrs = { version = "0.3", default-features = false, features = ["alloc-only"] }

[build-dependencies]
pbrs = { version = "0.3", default-features = false, features = ["codegen"] }
```

You must name `alloc-only`. Turning off the default features still uses the
standard library. If another dependency turns on `std` for the same build of
`pbrs`, `std` wins.

## Generate and include the messages

Put your schema in `proto/message.proto` and select the same mode in `build.rs`.

```rust
fn main() -> Result<(), pbrs::codegen::CodegenError> {
    pbrs::codegen::Config::new()
        .alloc_only(true)
        .compile_protos(&["message.proto"], &["proto"])?;
    Ok(())
}
```

Include the result in your library.

```rust
#![no_std]
extern crate alloc;

pub mod messages {
    include!(concat!(env!("OUT_DIR"), "/mod.rs"));
}
```

`alloc_only(true)` turns off reflection, JSON, text, service stubs and shared
descriptors. If you turn one of them on as well, generation fails with an error.

## Build

```sh
rustup target add thumbv7em-none-eabi
cargo build --target thumbv7em-none-eabi
```

Build for the bare-metal target. `alloc-only` without `std` does not compile for
an operating system target. To run your message code in a test on your computer,
turn on `std` there.

## Know the costs

Nested messages are built on first read, as usual. Without `std`, two threads
or interrupts that read the same child at the same time can both build it. One
result is kept and the other is dropped, so expect an extra allocation.

Performance of this mode has not been measured.

The [test build](../../tests/proof/alloc_runtime/README.md) compiles pbrs and
Prost messages for the target and runs the same checks on a computer with `std`.

## Next steps

- [Use generated messages](messages.md). The accessors are the same.
- [Set up code generation](codegen.md) for other options.
- [Check supported platforms](../support-policy.md).
