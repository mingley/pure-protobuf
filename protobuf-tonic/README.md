# protobuf-tonic

Faster messages for Tonic. You keep Tonic's transport, routing and Tower
middleware, and this crate supplies the codec that encodes and decodes the
messages.

[Tonic guide](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/tonic.md) · [API](https://docs.rs/protobuf-tonic) · [Benchmarks](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)

- **Keep your Prost structs** with `FastProstCodec`. Only the build changes.
- **Or use [pbrs](https://docs.rs/pbrs) messages** with `ProtobufCodec`, for the
  largest gain on calls that carry many records.
- **Move gradually.** Both kinds of service run on one Tonic server, with all
  four call shapes.

It works with Tonic 0.14 and needs Rust 1.88 or later. Older Tonic releases
are unsupported.

## Existing Tonic service

[Make a Tonic service faster](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/tonic.md)
shows both changes line by line. To keep your Prost structs, replace
`tonic-prost` with this crate and `tonic-prost-build` with
[`protobuf-tonic-build`](https://github.com/mingley/pure-protobuf/blob/main/protobuf-tonic-build/README.md).
That crate generates the usual structs and derives `FastMessage` for them.

## Installation

The rest of this page builds a new service with pbrs messages. Put `protoc` on your
`PATH`, or [build without it](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md#build-without-protoc)
from a saved descriptor set.

```sh
cargo new --lib hello-tonic
cd hello-tonic
mkdir proto src/bin
```

Replace the `[dependencies]` section of `Cargo.toml` with this block.

```toml file=Cargo.toml
[dependencies]
pbrs = "0.3"
protobuf-tonic = "0.2"
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }

[build-dependencies]
pbrs = "0.3"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
protobuf-tonic = { git = "https://github.com/mingley/pure-protobuf" }
```

<a id="usage"></a>

## Quickstart

Define the service in `proto/hello.proto`.

```protobuf file=proto/hello.proto
syntax = "proto3";
package hello;

service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
}

message HelloRequest { string name = 1; }
message HelloReply { string message = 1; }
```

Create `build.rs` beside `Cargo.toml` and select Tonic stubs. By default the
generator targets [pbrs-grpc](https://docs.rs/pbrs-grpc) instead.

```rust file=build.rs
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .compile_protos(&["proto/hello.proto"], &["proto"])?;
    Ok(())
}
```

Replace `src/lib.rs` so both binaries use the same generated types.

```rust file=src/lib.rs
include!(concat!(env!("OUT_DIR"), "/hello.rs"));
```

Implement the service in `src/bin/server.rs`.

```rust file=src/bin/server.rs
use hello_tonic::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs::proto;
use tonic::transport::Server;
use tonic::{Request, Response, Status};

struct MyGreeter;

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let message = format!("Hello, {}!", request.get_ref().name());
        Ok(Response::new(proto!(HelloReply { message: message })))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = "127.0.0.1:50051".parse()?;
    Server::builder()
        .add_service(GreeterServer::new(MyGreeter))
        .serve(addr)
        .await?;
    Ok(())
}
```

Call the service from `src/bin/client.rs`.

```rust file=src/bin/client.rs
use hello_tonic::{GreeterClient, HelloRequest};
use pbrs::proto;
use tonic::Request;
use tonic::transport::Channel;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channel = Channel::from_static("http://127.0.0.1:50051")
        .connect()
        .await?;
    let mut client = GreeterClient::new(channel);
    let request = Request::new(proto!(HelloRequest { name: "Ada" }));
    let reply = client.say_hello(request).await?;
    println!("{}", reply.get_ref().message());
    Ok(())
}
```

Run `cargo run --bin server`, then `cargo run --bin client` in a second
terminal. The client prints `Hello, Ada!`.

<a id="existing-services"></a>

## Good to know

- **pbrs messages are not Prost types.** They implement `Parse` and `Serialize`.
  For an API that requires `prost::Message`, convert with
  [`pbrs_to_prost`](https://docs.rs/protobuf-tonic/latest/protobuf_tonic/fn.pbrs_to_prost.html)
  or [`prost_to_pbrs`](https://docs.rs/protobuf-tonic/latest/protobuf_tonic/fn.prost_to_pbrs.html).
  Both types must have compatible schemas. Each call encodes one message and
  decodes the other.
- **Limits.** Set `max_decoding_message_size` and `max_encoding_message_size`
  on the generated client and server.
- **TLS.** The quickstart uses plaintext on loopback. Configure TLS on your
  Tonic transport.
- **Trailers.** Tonic 0.14 has no `Response::trailers()` accessor for
  successful unary calls.

## Learn more

- [Use generated messages](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/messages.md)
- [Set up code generation](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md)
- [Compare Tonic and pbrs-grpc](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/comparison.md)

## License

Choose the [MIT License](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-MIT) or [Apache License, Version 2.0](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-APACHE).
