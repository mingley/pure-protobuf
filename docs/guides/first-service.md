# Build your first gRPC service

Build a server and a client with `pbrs-grpc`, starting from an empty directory.
The client makes one unary call and one streaming call, each with a deadline.
The server finishes open calls before it exits.

You need Rust 1.85 or later and `protoc` on your `PATH`. To build without
`protoc`, start with a [checked descriptor set](codegen.md#build-without-protoc).

**On this page**

- [Create the project](#create-the-project)
- [Describe the service](#describe-the-service)
- [Write the server](#write-the-server)
- [Write the client](#write-the-client)
- [Run it](#run-it)
- [Before you deploy](#before-you-deploy)

## Create the project

```sh
cargo new --lib hello-grpc
cd hello-grpc
mkdir proto src/bin
```

Replace the `[dependencies]` section of `Cargo.toml` with this block. `pbrs`
appears twice because the build script generates code with it and the program
uses its runtime. Keep both on the same version.

```toml file=Cargo.toml
[dependencies]
pbrs = "0.3"
pbrs-grpc = "0.2"
tokio = { version = "1", features = ["rt-multi-thread", "macros", "signal", "time"] }

[build-dependencies]
pbrs = "0.3"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
pbrs-grpc = { git = "https://github.com/mingley/pure-protobuf" }
```

## Describe the service

Save this schema as `proto/hello.proto`. The word `stream` means that
`LotsOfReplies` answers one request with many messages.

```protobuf file=proto/hello.proto
syntax = "proto3";
package hello;

service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
  rpc LotsOfReplies (HelloRequest) returns (stream HelloReply);
}

message HelloRequest { string name = 1; }
message HelloReply { string message = 1; }
```

Create `build.rs` next to `Cargo.toml`. Cargo runs it before compiling your
code. It writes the messages, the `Greeter` trait, `GreeterServer` and
`GreeterClient` to one file.

```rust file=build.rs
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/hello.proto"], &["proto"])?;
    Ok(())
}
```

Replace `src/lib.rs` with one line, so that the server and the client share the
generated types.

```rust file=src/lib.rs
include!(concat!(env!("OUT_DIR"), "/hello.rs"));
```

## Write the server

Save this as `src/bin/server.rs`.

```rust file=src/bin/server.rs
use std::time::Duration;

use hello_grpc::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs::proto;
use pbrs_grpc::{Request, Response, Status, Streaming};

struct MyGreeter;

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name();
        if name.is_empty() {
            return Err(Status::invalid_argument("name is required"));
        }
        let message = format!("Hello, {name}!");
        Ok(Response::new(proto!(HelloReply { message: message })))
    }

    async fn lots_of_replies(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let name = request.into_inner().name().to_string();
        let (tx, replies) = Streaming::channel(1);
        tokio::spawn(async move {
            for n in 1..=5 {
                let message = format!("Hello #{n}, {name}!");
                let reply = proto!(HelloReply { message: message });
                if tx.send(reply).await.is_err() {
                    return; // The client has gone away.
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        Ok(Response::new(replies))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = "127.0.0.1:50051".parse()?;
    println!("listening on {addr}");
    GreeterServer::new(MyGreeter)
        .timeout(Duration::from_secs(30))
        .max_connection_age_grace(Duration::from_secs(5))
        .serve_until_shutdown(addr, async {
            tokio::signal::ctrl_c().await.ok();
        })
        .await?;
    println!("drained");
    Ok(())
}
```

- **Unary.** `say_hello` returns one reply or a `Status`. The client receives
  the code and message of that status.
- **Streaming.** `lots_of_replies` returns the receiving half of a channel at
  once, and a task fills it. The channel holds one message, so a slow client
  slows the task down instead of filling memory. `send` fails once the client
  has gone.
- **Deadline.** `timeout` caps every call at 30 seconds. A client can ask for
  less.
- **Shutdown.** On Ctrl-C the server stops accepting connections and gives
  open calls five seconds to finish. After that it cancels them.

## Write the client

Save this as `src/bin/client.rs`.

```rust file=src/bin/client.rs
use std::time::Duration;

use hello_grpc::{GreeterClient, HelloRequest};
use pbrs::proto;
use pbrs_grpc::{Code, Request, Status};

fn hello(timeout: Duration) -> Request<HelloRequest> {
    let mut request = Request::new(proto!(HelloRequest { name: "Ada" }));
    request.set_timeout(timeout);
    request
}

async fn print_replies(client: &GreeterClient, timeout: Duration) -> Result<(), Status> {
    let mut replies = client.lots_of_replies(hello(timeout)).await?.into_inner();
    while let Some(reply) = replies.message().await? {
        println!("{}", reply.message());
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = GreeterClient::connect("127.0.0.1:50051").await?;

    let reply = client.say_hello(hello(Duration::from_secs(1))).await?;
    println!("{}", reply.get_ref().message());

    match print_replies(&client, Duration::from_millis(500)).await {
        Err(status) if status.code() == Code::DeadlineExceeded => println!("out of time"),
        other => other?,
    }

    print_replies(&client, Duration::from_secs(5)).await?;
    Ok(())
}
```

`set_timeout` sends the deadline to the server and enforces it in the client.
It covers the whole call, including every message of a stream. Set one on every
call, because calls have no deadline by default.

`message()` returns `None` only after the server reports success. Read until
then, or you can miss an error that arrives after the last message.

A `GreeterClient` is cheap to clone and runs many calls over one connection.
Create it once and reuse it.

## Run it

Start the server, then run the client in a second terminal.

```sh
cargo run --bin server
cargo run --bin client
```

The client prints the unary reply. Its first stream runs out of time after
about half a second, and its second one completes.

```text
Hello, Ada!
Hello #1, Ada!
Hello #2, Ada!
Hello #3, Ada!
out of time
Hello #1, Ada!
Hello #2, Ada!
Hello #3, Ada!
Hello #4, Ada!
Hello #5, Ada!
```

To see the graceful shutdown, run the client again and press Ctrl-C in the
server's terminal during the last stream. The client still gets all five
replies, and the server then prints `drained`.

## Before you deploy

This server speaks plaintext on loopback and has no limit on connections or
concurrent calls. The [production guide](production-service.md) adds TLS,
limits, health checks and a readiness signal.

## Next steps

- [Write all four call shapes](rpc-shapes.md), including uploads and two-way streams.
- [Prepare a service for production](production-service.md).
- [Add authentication and metadata](interceptors.md) with interceptors.
- [Use generated messages](messages.md) for lists, maps and optional fields.
