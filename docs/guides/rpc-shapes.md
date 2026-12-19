# Implementing the four gRPC call shapes

Run the [Greeter](../../examples/greeter/README.md) from the repository
root with `protoc` installed. Each `recipe_` test checks reply content,
final status and shutdown.

```sh
cargo test --locked -p pbrs-grpc-example-greeter --lib recipe_
cargo run --locked -p pbrs-grpc-example-greeter
```

## 1. Proto definition

In [hello.proto](../../examples/greeter/proto/hello.proto), `stream` on
either side of a method means that side can send zero or more messages.
[build.rs](../../examples/greeter/build.rs) generates the `Greeter` trait
and `GreeterClient`. See [MyGreeter and its tests](../../examples/greeter/src/lib.rs)
for both sides of each call.

The Rust blocks below form one client program. To try it separately, put
them in order in `examples/greeter/examples/walkthrough.rs`, creating the
`examples` subdirectory if needed. Run
`cargo run --locked -p pbrs-grpc-example-greeter --example walkthrough`.

```rust
use pbrs_grpc_example_greeter::{
    GreeterClient, HelloReply, HelloRequest, Request, Status, StreamSender, Streaming, greeter,
    serve,
};

fn hello(name: &str) -> HelloRequest {
    let mut message = HelloRequest::new();
    message.set_name(name);
    message
}
```

<a id="server-implementation"></a><a id="client-call"></a><a id="run-this-recipe"></a>

## 2. Unary RPC

`SayHello` returns one message or a `Status`. The server rejects an empty
name with `INVALID_ARGUMENT`. Use `?` to propagate a failure or match
`status.code()` to handle it.

```rust
async fn unary(client: &GreeterClient) -> Result<(), Status> {
    let response = client.say_hello(Request::new(hello("Ada"))).await?;
    println!("{}", response.get_ref().message());
    Ok(())
}
```

<a id="reading-a-stream"></a>

<a id="server-implementation-1"></a><a id="client-call-1"></a><a id="run-this-recipe-1"></a>

## 3. Server-streaming RPC

`ServerHello` returns a stream of three replies. Each read can fail, even
after the last expected message. Reading through `None` checks the final
status. Process each message as it arrives to keep memory bounded.

```rust
async fn read(mut replies: Streaming<HelloReply>) -> Result<(), Status> {
    while let Some(reply) = replies.message().await? {
        println!("{}", reply.message());
    }
    Ok(())
}

async fn download(client: &GreeterClient) -> Result<(), Status> {
    let response = client.server_hello(Request::new(hello("Ada"))).await?;
    read(response.into_inner()).await
}
```

A server that fills a `Streaming::channel` before returning its response
must fit the whole batch in the queue. This Greeter caps the name at
128 bytes and queues exactly three replies in three slots. For a longer
stream, return the reader first and [produce replies concurrently](../../examples/greeter/src/production.rs).

<a id="writing-a-stream"></a><a id="client-streaming"></a>

<a id="server-implementation-2"></a><a id="client-call-2"></a><a id="run-this-recipe-2"></a>

## 4. Client-streaming RPC

`ClientHello` returns a bounded sender and a call future. Poll them
together. If the sender fills its queue before the call is polled,
neither side can make progress. A successful `send` only confirms the
message entered the queue.

```rust
async fn send(tx: StreamSender<HelloRequest>) -> Result<(), Status> {
    for name in ["Grace", "Alan"] {
        tx.send(hello(name)).await?;
    }
    tx.close();
    Ok(())
}

async fn upload(client: &GreeterClient) -> Result<(), Status> {
    let (tx, call) = client.client_hello(Request::new(()));
    let (response, ()) = tokio::try_join!(call, send(tx))?;
    println!("{}", response.get_ref().message());
    Ok(())
}
```

The server reads through end-of-stream before replying `hello Grace, Alan`.
Close or drop **every** sender handle to signal that the upload is done.
The plaintext Greeter limits the combined greeting to 64 KiB. A per-message
limit alone cannot bound a handler that accumulates many requests.

<a id="server-implementation-3"></a><a id="client-call-3"></a><a id="run-this-recipe-3"></a>

## 5. Bidirectional streaming RPC

`StreamHello` allows both directions to progress independently. A server
may wait for input before sending response headers. Start sending while
waiting for the call, then keep reading even after closing the sender.

```rust
async fn bidi(client: &GreeterClient) -> Result<(), Status> {
    let (tx, call) = client.stream_hello(Request::new(()));
    let receive = async { read(call.await?.into_inner()).await };
    tokio::try_join!(receive, send(tx))?;
    Ok(())
}
```

The checkout's Greeter maps the input stream directly to replies with
`Streaming::from_stream`. An input error ends the response with an error
after earlier replies. Dropping the response also drops the input.

## 6. Stream lifecycle, error handling, and clean shutdown

<a id="streaming-boundaries"></a><a id="explicit-error-handling--cancellation"></a>
<a id="explicit-error-handling-cancellation"></a>

- Use `trailers().await?` to read trailing metadata. Calling it early
  discards unread replies and checks the final status. The
  [deadline](../service-config.md#can-i-read-trailers-after-the-deadline)
  still applies while a stream is open.
- Drop an unfinished client call or response stream to cancel it. In a
  separate server producer, watch `Request::cancelled()` or `tx.closed()`
  while waiting for work. Use `tx.fail(status).await` to end a response
  with an error.
- For a [bounded shutdown](production-service.md#graceful-shutdown),
  withdraw readiness, signal the listener and wait for active calls to
  drain within the grace period.

<a id="clean-server-shutdown"></a>

The example uses one loopback server and reuses its client. Wait for
shutdown even if one of the calls fails.

```rust
#[tokio::main]
async fn main() -> Result<(), Status> {
    let live = serve().await?;
    let result = async {
        let client = greeter(live.addr).await?;
        unary(&client).await?;
        download(&client).await?;
        upload(&client).await?;
        bidi(&client).await
    }
    .await;
    live.shutdown().await;
    result
}
```

## 7. Fresh-directory setup (published crates)

For a new project, follow the [standalone unary quickstart](../../pbrs-grpc/README.md#installation).
Use the [four-method schema](../../examples/greeter/proto/hello.proto)
to generate streaming methods. The `serve` and `greeter` helpers above
belong to this repository's example crate. In your own service implement
the generated trait and use `GreeterClient::connect`.

[Back to the gRPC guide](../grpc.md)
