# Generate your first Rust message

Use `pbrs` to turn a `.proto` file into Rust types at build time. This
example writes a `Person` to a byte vector, parses it, and prints the name.

Install Rust 1.85 or later and put `protoc` on your `PATH`. To build
without `protoc`, start with a [checked descriptor set](codegen.md#generating-from-a-checked-descriptor-set).

## Create a project

```sh
cargo new --bin person-example
cd person-example
mkdir proto
```

Add `pbrs` to the existing `[dependencies]` section of `Cargo.toml` and
create a `[build-dependencies]` section. Use the same version in both.
The build script generates code and the application uses the runtime.

```toml
[dependencies]
pbrs = "0.2"

[build-dependencies]
pbrs = "0.2"
```

## Describe the message

Save this schema as `proto/person.proto`.

```protobuf
syntax = "proto3";
package tutorial;

message Person {
  string name = 1;
  int32 id = 2;
  string email = 3;
  repeated string phones = 4;
}
```

## Generate the Rust code

Create `build.rs` next to `Cargo.toml`. Cargo runs it before compiling
your application and places `person.rs` in `OUT_DIR`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/person.proto"], &["proto"])?;
    Ok(())
}
```

## Write and read a message

Replace `src/main.rs` with the following code.

```rust
use pbrs::prelude::*;

include!(concat!(env!("OUT_DIR"), "/person.rs"));

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut person = Person::new();
    person.set_name("Ada Lovelace");
    person.set_id(42);
    person.set_email("ada@example.com");
    person.phones_mut().push("555-0100");

    let bytes = person.serialize()?;
    let decoded = Person::parse(&bytes)?;
    assert_eq!(decoded.id(), 42);
    println!("{}", decoded.name());
    Ok(())
}
```

```sh
cargo run --quiet
```

You should see `Ada Lovelace`. If compilation reports a missing `pbrs::rt`
function, [check your generator and runtime versions](../codegen-compatibility.md#troubleshoot-a-missing-runtime-helper).

## Where to go next

- [Choose Cargo features](codegen.md#cargo-features) to trim the runtime or enable reflection.
- [Select a stub mode](codegen.md#stub-generation-summary) when your schema defines services.
  The default generates a native `pbrs-grpc` client and server.
- [Use the standalone plugin](codegen.md#installation) if you already invoke `protoc` directly.
- [Read and edit a message from descriptors](codegen.md#read-and-edit-a-message-with-runtime-descriptors) when you only know the schema at runtime.
