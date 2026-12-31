# Write the four gRPC call shapes

A gRPC method can stream in either direction. This page shows how to call each
of the four shapes with `pbrs-grpc`, and what to watch for on the server.

If you have not built a service yet, start with
[your first gRPC service](first-service.md).

**On this page**

- [Compare the shapes](#compare-the-shapes)
- [Set up the example](#set-up-the-example)
- [Unary](#unary)
- [Server streaming](#server-streaming)
- [Client streaming](#client-streaming)
- [Bidirectional streaming](#bidirectional-streaming)
- [End, cancel or fail a stream](#end-cancel-or-fail-a-stream)
- [Run the example](#run-the-example)

## Compare the shapes

| Shape | Handler receives | Handler returns | Client call returns |
| --- | --- | --- | --- |
| Unary | `Request<T>` | `Response<U>` | A future |
| Server streaming | `Request<T>` | `Response<Streaming<U>>` | A future |
| Client streaming | `Request<Streaming<T>>` | `Response<U>` | A sender and a future |
| Bidirectional | `Request<Streaming<T>>` | `Response<Streaming<U>>` | A sender and a future |

In the `.proto` file, `stream` on either side of a method means that side can
send zero or more messages.

<a id="1-proto-definition"></a>

## Set up the example

The code uses the [Greeter example](../../examples/greeter/README.md) in this
repository. Its [schema](../../examples/greeter/proto/hello.proto) has one
method of each shape, and [`MyGreeter`](../../examples/greeter/src/lib.rs)
implements all four. The `serve` and `greeter` helpers come from that crate.

The Rust blocks on this page form one client program. To run it, clone the
repository and put them in order in
`examples/greeter/examples/walkthrough.rs`. Create the inner `examples`
directory if needed, then run this from the repository root.

```sh
cargo run --locked -p pbrs-grpc-example-greeter --example walkthrough
```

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
<a id="2-unary-rpc"></a>

## Unary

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
<a id="3-server-streaming-rpc"></a>

## Server streaming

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

**On the server,** return the reader first and let a task send the replies, as
in [your first service](first-service.md#write-the-server). A handler can fill
a `Streaming::channel` before it returns only if the whole batch fits in the
queue. This Greeter does that with exactly three replies in three slots.

<a id="writing-a-stream"></a>
<a id="server-implementation-2"></a><a id="client-call-2"></a><a id="run-this-recipe-2"></a>
<a id="4-client-streaming-rpc"></a>

## Client streaming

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

Close or drop **every** sender handle to signal that the upload is done. The
server reads to the end of the stream before it replies `hello Grace, Alan`.

**On the server,** limit what a handler collects. The per-message limit does
not bound a handler that keeps many messages, so this Greeter caps the
combined greeting at 64 KiB.

<a id="server-implementation-3"></a><a id="client-call-3"></a><a id="run-this-recipe-3"></a>
<a id="5-bidirectional-streaming-rpc"></a>

## Bidirectional streaming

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

**On the server,** this Greeter maps the input stream directly to replies with
`Streaming::from_stream`. An input error ends the response with an error,
after any earlier replies. Dropping the response also drops the input.

<a id="6-stream-lifecycle-error-handling-and-clean-shutdown"></a>

## End, cancel or fail a stream

<a id="streaming-boundaries"></a><a id="explicit-error-handling--cancellation"></a>
<a id="explicit-error-handling-cancellation"></a>

- **Read trailing metadata.** Use `trailers().await?`. Calling it early
  discards unread replies and checks the final status. The
  [deadline](../service-config.md#can-i-read-trailers-after-the-deadline)
  still applies while a stream is open.
- **Cancel.** Drop an unfinished client call or response stream to cancel it.
- **Notice a cancel on the server.** In a task that produces replies, watch
  `Request::cancelled()` or `tx.closed()` while it waits for work.
- **End a response with an error.** Use `tx.fail(status).await`.
- **Shut down.** [Withdraw readiness](production-service.md#graceful-shutdown),
  signal the listener and wait for active calls to drain within the grace
  period.

<a id="clean-server-shutdown"></a>

## Run the example

The program uses one loopback server and reuses its client. It waits for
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

The repository's own tests check the replies, the final status and the shutdown
of each shape.

```sh
cargo test --locked -p pbrs-grpc-example-greeter --lib recipe_
```

<a id="7-fresh-directory-setup-published-crates"></a>

## Next steps

- [Build your first gRPC service](first-service.md) in a crate of your own.
- [Prepare a service for production](production-service.md) with TLS, limits and health checks.
- [Add authentication and metadata](interceptors.md) with interceptors.
- [Read the gRPC guide](../grpc.md) for retries, codecs and Tower.
