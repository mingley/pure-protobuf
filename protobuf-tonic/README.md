# protobuf-tonic

Keep Tonic 0.14's transport and Tower middleware while using
[pbrs](https://docs.rs/pbrs) messages. The generated client and server use
`ProtobufCodec` for all four RPC shapes. This adapter requires Rust 1.88 or
newer. Older Tonic releases are unsupported.

[API](https://docs.rs/protobuf-tonic) · [Migration guide](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/migration.md) · [Benchmarks](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)

## Usage

Install `protoc` to compile a `.proto` file, or
[generate from a saved descriptor set](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md#generating-from-a-checked-descriptor-set).

```sh
cargo new --lib hello-tonic
cd hello-tonic
mkdir proto src/bin
```

Replace the dependencies section in `Cargo.toml` with the following.

```toml
[dependencies]
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }
pbrs = "0.2"
protobuf-tonic = "0.1"
http = "1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }

[build-dependencies]
pbrs = "0.2"
```

Define the service in `proto/hello.proto`.

```protobuf
syntax = "proto3";
package hello;

service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
}

message HelloRequest { string name = 1; }
message HelloReply { string message = 1; }
```

Select Tonic stubs in `build.rs`. The default generator targets the native
[pbrs-grpc](https://docs.rs/pbrs-grpc) transport.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .compile_protos(&["proto/hello.proto"], &["proto"])?;
    Ok(())
}
```

Replace `src/lib.rs` so both binaries use the same generated types.

```rust
include!(concat!(env!("OUT_DIR"), "/hello.rs"));
```

Implement the service in `src/bin/server.rs`.

```rust
use hello_tonic::{Greeter, GreeterServer, HelloReply, HelloRequest};
use tonic::transport::Server;
use tonic::{Request, Response, Status};

struct MyGreeter;

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut reply = HelloReply::new();
        reply.set_message(format!("Hello, {}!", request.get_ref().name()));
        Ok(Response::new(reply))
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

```rust
use hello_tonic::{GreeterClient, HelloRequest};
use tonic::Request;
use tonic::transport::Channel;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channel = Channel::from_static("http://127.0.0.1:50051")
        .connect()
        .await?;
    let mut client = GreeterClient::new(channel);
    let mut request = HelloRequest::new();
    request.set_name("Ada");
    let reply = client.say_hello(Request::new(request)).await?;
    println!("{}", reply.get_ref().message());
    Ok(())
}
```

Run `cargo run --bin server` and then `cargo run --bin client` in a second
terminal. The client prints `Hello, Ada!`.

## Existing services

- **Message types.** Generated types implement `Parse` and `Serialize`.
  For APIs that require `prost::Message`, convert wire-compatible schemas
  with [`prost_to_pbrs`](https://docs.rs/protobuf-tonic/latest/protobuf_tonic/fn.prost_to_pbrs.html)
  or [`pbrs_to_prost`](https://docs.rs/protobuf-tonic/latest/protobuf_tonic/fn.pbrs_to_prost.html).
  Each conversion encodes into one owned buffer and passes it to the decoder.
- **Streaming.** Add `tokio-stream = "0.1"` for generated streaming services.
  Tonic 0.14 has no `Response::trailers()` accessor for successful unary calls.
- **Deployment.** The example uses plaintext on loopback. Configure TLS on
  your Tonic transport. Set `max_decoding_message_size` and
  `max_encoding_message_size` on the generated client and server.

## License

Choose the [MIT License](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-MIT) or [Apache License, Version 2.0](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-APACHE).
