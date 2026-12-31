# Generate your first Rust message

Turn a `.proto` file into Rust types at build time. This example writes a
`Person` to bytes, reads it back and prints the name.

You need Rust 1.85 or later and `protoc` on your `PATH`. To build without
`protoc`, start with a [checked descriptor set](codegen.md#build-without-protoc).

## Create a project

```sh
cargo new person-example
cd person-example
mkdir proto
```

Replace the `[dependencies]` section of `Cargo.toml` with this block. `pbrs`
appears twice because the build script generates code with it and the program
uses its runtime. Keep both on the same version.

```toml file=Cargo.toml
[dependencies]
pbrs = "0.3"

[build-dependencies]
pbrs = "0.3"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
```

## Describe the message

Save this schema as `proto/person.proto`.

```protobuf file=proto/person.proto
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

Create `build.rs` next to `Cargo.toml`. Cargo runs it before compiling your
program. It writes `person.rs` to a build directory that Cargo calls `OUT_DIR`.

```rust file=build.rs
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/person.proto"], &["proto"])?;
    Ok(())
}
```

## Write and read a message

Replace `src/main.rs` with this program.

```rust file=src/main.rs
use pbrs::prelude::*;

include!(concat!(env!("OUT_DIR"), "/person.rs"));

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut person = proto!(Person {
        name: "Ada Lovelace",
        id: 42,
        phones: ["555-0100"],
    });
    person.set_email("ada@example.com");

    let bytes = person.serialize()?;
    let decoded = Person::parse(&bytes)?;

    assert_eq!(decoded.id(), 42);
    println!("{}", decoded.name());
    Ok(())
}
```

`proto!` builds a message with the syntax of a struct literal. Each field also
has a getter and a setter. The prelude brings in `parse`, `serialize` and the
other message methods.

```sh
cargo run --quiet
```

You should see `Ada Lovelace`. If the compiler reports a missing `pbrs::rt`
function, [check that your generator and runtime versions match](../codegen-compatibility.md#troubleshoot-a-missing-runtime-helper).

## Next steps

- [Use generated messages](messages.md) for lists, maps, oneofs and optional fields.
- [Build your first gRPC service](first-service.md) from a schema with a `service`.
- [Set up code generation](codegen.md) for imports, features and the `protoc` plugin.
- [Swap Prost messages in a Tonic service](tonic.md#switch-to-pbrs-messages).
