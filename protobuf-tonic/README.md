# protobuf-tonic

Use [pbrs](https://docs.rs/pbrs) messages with Tonic. You keep Tonic's
transport, routing and Tower middleware, and this crate supplies the codec
that encodes and decodes the messages.

[Tonic guide](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/tonic.md) · [API](https://docs.rs/protobuf-tonic) · [Benchmarks](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)

- **All four call shapes** work through `ProtobufCodec`.
- **Swap messages only.** An existing `tonic-prost-build` setup can keep
  generating its clients and servers.
- **Move gradually.** Prost and pbrs services run on one Tonic server.

It works with Tonic 0.14 and needs Rust 1.88 or later. Older Tonic releases
are unsupported.

## Existing Tonic service

Follow [Use pbrs messages with Tonic](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/tonic.md).
It shows the change to `Cargo.toml`, `build.rs` and your handlers, line by line.

## Installation

For a new service, put `protoc` on your `PATH`, or
[build without it](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md#build-without-protoc)
from a saved descriptor set.

```sh
cargo new --lib hello-tonic
cd hello-tonic
mkdir proto src/bin
```

Replace the `[dependencies]` section of `Cargo.toml` with this block. Add
`tokio-stream = "0.1"` when your service has streaming methods.

```toml file=Cargo.toml
[dependencies]
pbrs = "0.3"
protobuf-tonic = "0.2"
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }
http = "1"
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

- **Not Prost types.** Generated messages implement `Parse` and `Serialize`.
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
