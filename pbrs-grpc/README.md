# pbrs-grpc

A gRPC client and server for Rust on Tokio and HTTP/2. Generate unary and
streaming services with [pbrs](https://docs.rs/pbrs), or
[keep your Prost messages](https://github.com/mingley/pure-protobuf/blob/main/examples/tonic-ports/README.md)
and enable the `prost` feature.

[API](https://docs.rs/pbrs-grpc) · [Greeter example](https://github.com/mingley/pure-protobuf/blob/main/examples/greeter/README.md) · [Benchmarks](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)

## Installation

Use Rust 1.85 or newer and put `protoc` on your `PATH` to compile a schema.
You can also [generate from a saved descriptor set](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md#generating-from-a-checked-descriptor-set)
without installing `protoc` on the build machine.

```sh
cargo new --lib hello-grpc
cd hello-grpc
mkdir proto src/bin
```

Replace the dependencies section in `Cargo.toml` with the following.

```toml
[dependencies]
pbrs = "0.2"
pbrs-grpc = "0.1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }

[build-dependencies]
pbrs = "0.2"
```

## Quickstart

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

Create `build.rs` beside `Cargo.toml`. The generator emits native stubs by default.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/hello.proto"], &["proto"])?;
    Ok(())
}
```

Replace `src/lib.rs` so both binaries use the same generated types.

```rust
include!(concat!(env!("OUT_DIR"), "/hello.rs"));
```

Implement the service in `src/bin/server.rs`.

```rust
use hello_grpc::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Request, Response, Status};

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
    GreeterServer::new(MyGreeter).serve(addr).await?;
    Ok(())
}
```

Call the service from `src/bin/client.rs`.

```rust
use hello_grpc::{GreeterClient, HelloRequest};
use pbrs_grpc::Request;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = GreeterClient::connect("127.0.0.1:50051").await?;
    let mut request = HelloRequest::new();
    request.set_name("Ada");
    let reply = client.say_hello(Request::new(request)).await?;
    println!("{}", reply.get_ref().message());
    Ok(())
}
```

Run `cargo run --bin server` and then `cargo run --bin client` in a second
terminal. The client prints `Hello, Ada!`. For streaming, see
[all four call shapes](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/rpc-shapes.md).

## Configuration and behavior

This example uses plaintext on loopback. Before deploying a service, follow
the [production guide](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/production-service.md).

- **TLS.** Use `serve_tls` and `connect_tls`. Built-in TLS uses rustls with
  Graviola and WebPKI verification on x86-64 and AArch64. On other targets,
  supply a rustls configuration with a crypto provider and peer verification
  via `ClientTls::from_rustls` or `ServerTls::from_rustls`. TLS requires ALPN
  `h2`. Authorize mTLS callers using the verified `Request::peer_identity`.
- **Limits.** Incoming messages default to 4 MiB. Connection and RPC counts
  are uncapped by default. Set `max_concurrent_connections`, `max_concurrent_rpcs`
  and deadlines. [Transport limits](https://github.com/mingley/pure-protobuf/blob/main/docs/resource-budgets.md)
  cover only part of the process's memory.
- **Lifecycle.** Reuse the client across calls, review [retry behavior](https://github.com/mingley/pure-protobuf/blob/main/docs/retry-contract.md)
  before replaying writes, and [drain active calls](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/production-service.md#3-readiness-overload-and-graceful-drain)
  on shutdown.

## Optional features

| Feature | Minimum Rust | Purpose |
| --- | --- | --- |
| `prost` | 1.85 | Send and receive `prost::Message` types |
| `tower` | 1.85 | [Co-host with Axum](https://github.com/mingley/pure-protobuf/blob/main/examples/axum-cohost/README.md) or layer middleware on client calls |
| `grpc-web` | 1.85 | HTTP/2 unary and server streaming with [explicit CORS controls](https://github.com/mingley/pure-protobuf/blob/main/docs/grpc.md#grpc-web) |
| `native-roots` | 1.85 | Use the operating system's trust store |
| `otel` | 1.85 | Install [OpenTelemetry observers](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/operations.md) |
| `xds` | 1.85 | [Route calls](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/xds.md) with an xDS control plane |
| `zstd` | 1.87 | Add Zstandard to the built-in gzip and deflate codecs |
| `tonic`, `tonic-gzip` | 1.88 | Mount native and Tonic services together, optionally with Tonic gzip |
| `copy-counts`, `h2-trace` | 1.85 | Instrument copies and scheduling or trace the HTTP/2 backend |

## License

Choose the [MIT License](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-MIT) or [Apache License, Version 2.0](https://github.com/mingley/pure-protobuf/blob/main/LICENSE-APACHE).
