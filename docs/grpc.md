# Build a gRPC service

Define a protobuf service, generate Rust messages and stubs, then implement
the generated service trait. This guide walks through a unary call and points
to the guides for streaming, TLS, middleware, and operations.

To run a working service first:

```sh
cargo run -p pbrs-grpc-example-greeter
cargo test -p pbrs-grpc-example-greeter
```

Run these from the repository root with `protoc` installed. The
[greeter example](../examples/greeter/README.md) exercises all four RPC shapes.
The [status page](status.md) lists tested features and remaining work.

`pbrs-grpc` runs on prior-knowledge HTTP/2 with generated [`pbrs`](../README.md)
messages. See [architecture](architecture.md) for transport and runtime details.

<a id="quickstart"></a>
## Quickstart

### Installation

Add `pbrs` and `pbrs-grpc` from crates.io to `Cargo.toml`:

```toml
[dependencies]
pbrs = "0.2"
pbrs-grpc = "0.1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }

[build-dependencies]
pbrs = "0.2"
```

### Protocol definition (`proto/hello.proto`)

```protobuf
syntax = "proto3";
package hello;

service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
}

message HelloRequest {
  string name = 1;
}

message HelloReply {
  string message = 1;
}
```

### Code generation (`build.rs`)

By default, `compile_protos` emits native `pbrs-grpc` client and server stubs:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/hello.proto"], &["proto"])?;
    Ok(())
}
```

This application build step requires `protoc` on `PATH`. The
[checked descriptor-set workflow](guides/codegen.md#generating-from-a-checked-descriptor-set)
generates the same stubs without invoking `protoc` during the application build.

### Server implementation

Include the generated code, implement the `Greeter` trait, and start serving:

```rust
use pbrs_grpc::{Request, Response, Server, Status};

include!(concat!(env!("OUT_DIR"), "/hello.rs"));

#[derive(Clone)]
struct MyGreeter;

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name();
        let mut reply = HelloReply::new();
        reply.set_message(format!("Hello, {name}!"));
        Ok(Response::new(reply))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    GreeterServer::new(MyGreeter).serve("127.0.0.1:50051".parse()?).await?;
    Ok(())
}
```

### Client execution

```rust
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = GreeterClient::connect("127.0.0.1:50051").await?;
    let mut req = HelloRequest::new();
    req.set_name("Ada");

    let reply = client.say_hello(Request::new(req)).await?;
    println!("Response: {}", reply.get_ref().message());
    Ok(())
}
```

<a id="the-four-call-shapes"></a>
<a id="reading-a-stream"></a>
<a id="writing-a-stream"></a>
<a id="client-streaming"></a>
## The Four Call Shapes

`pbrs-grpc` supports all four standard gRPC communication patterns.

| Shape | How to think about it |
|---|---|
| Unary | One request, one response. |
| Server streaming | The client reads a stream through `Streaming<T>`. |
| Client streaming | The client sends a stream through `StreamSender<T>`. |
| Bidirectional streaming | Both sides exchange messages concurrently on one HTTP/2 stream. |

For complete examples, channel setup, and cancellation behavior, see the
[RPC shapes guide](guides/rpc-shapes.md).

The native response decoder uses an initial `grpc-status` on non-200 HTTP
responses when present. If it is absent, the
client maps the HTTP status using the [gRPC fallback table](https://github.com/grpc/grpc/blob/master/doc/http-grpc-status-mapping.md)
without waiting for the error body. A malformed initial `grpc-status` yields
`UNKNOWN`. An initial OK permits normal message decoding. When framing and
transport complete cleanly, a later error or malformed trailer status is
reported; trailers without a status preserve the initial OK. A truncated frame
or transport error can take precedence. This conservative handling of
contradictory status blocks differs from tonic. A status sent only in later
trailers on a non-200 response without an initial status is not currently
considered. While a unary or server-streaming request is still uploading, the
client reports non-200 error headers without waiting for upload credit, subject
to cancellation and deadlines. An initial `grpc-status: 0` does not complete
an unfinished upload. Non-200 responses remain committed for retry. Binary
logging records `ServerTrailer` when a peer rejects a call before the request
upload completes, keeps streaming peer `CANCELLED` statuses distinct from
client-initiated `Cancel` events, deduplicates local streaming cancellations,
and records unary cancellations both before logger setup and when a unary
`Streaming<T>` is dropped before trailers.

[Sequential retries](service-config.md#what-does-a-retry-look-like-in-the-log)
log one logical request and the selected response. In the
[Python gRPC comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a16-retry-20261212/README.md),
the peer saw two attempts and the client logged a single successful call.
With [unary hedging](service-config.md#which-server-answered-a-hedged-call),
the client also logs one request and the selected response. Even if
two backends receive the request, only the selected server supplies
the logged peer address. A queued native sender failure
emits no sender-failure event unless the upload loop reaches it.

A never-polled unary call or local validation rejection before call setup emits no entries. Methods excluded by the logger's
filter emit no entries, but a configured logger still enables cancellation
bookkeeping for those methods. An explicit cancellation can allocate logging
state and take extra locks. Dropping a call before its logger registers avoids
initializing that state, but still signals cancellation and wakes waiters.
If headers become visible only after a local reset, the client also treats them as committed
because the reset can hide whether they ended the stream. A trailers-only
rejection in that narrow race may therefore not be retried.

## Message codecs and Tower integration

Generated pbrs messages implement `pbrs_grpc::CodecMessage` automatically.
That trait is the native transport's message seam: pbrs keeps direct encode
into the gRPC frame, `Bytes`-backed parse for large fields, and shared outbound
segments for large `bytes` values. Hand-written or foreign message types can
implement `CodecMessage` and then use the same `Channel`, `Rpc`, `Streaming`,
and `StreamSender` APIs for all four RPC shapes.

The optional `tower` feature adds integration points without changing the
default dependency graph (older `0.1.0-alpha.2` releases did not include it):

```toml
pbrs-grpc = { version = "0.1", features = ["tower"] }
```

- `Router::into_tower_service()` exposes a native router as
  `tower::Service<http::Request<B>>` for co-hosting gRPC and REST routes.
  Request and response bodies stream independently through a flow-controlled
  HTTP/2 bridge. The adapter serves regular handlers, health and reflection.
  [Axum co-host example](../examples/axum-cohost/README.md)
- `Channel::tower_unary()`, `tower_server_streaming()`,
  `tower_client_streaming()` and `tower_bidi()` expose individual methods as
  Tower services. Apply caller-selected balancing, timeouts, concurrency
  limits, load shedding and tracing there.

Unary and server-streaming services accept `Request<Req>`. Client-streaming
and bidirectional services accept `Request<S>` where `S` is a sendable stream
of `Result<Req, Status>`. `Streaming::channel()` provides a bounded input:

```rust,no_run
use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request, Streaming};
use tower::ServiceExt;

# async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
let (tx, input) = Streaming::channel(4);
let service = channel.tower_bidi::<HelloRequest, HelloReply>(
    "/helloworld.Greeter/StreamHello",
);
let mut replies = service.oneshot(Request::new(input)).await?.into_inner();
let mut message = HelloRequest::new();
message.set_name("hello");
tx.send(message).await?;
tx.close();
while let Some(reply) = replies.message().await? {
    println!("{}", reply.message());
}
let trailers = replies.trailers().await?;
# let _ = trailers;
# Ok(())
# }
```

Request metadata, compression settings and gRPC deadlines are preserved.
Returned futures are native `Call`s, including their cancellation handles.
Response streams retain native trailers and deadline enforcement; dropping
one before EOF cancels the RPC. Client-streaming and bidirectional adapters
own the input stream without polling it until the returned call is polled.
Client-streaming reads input on the calling task. Bidirectional input uses
the native upload pump and continues after response headers arrive. Neither
adapter adds a forwarding task or an intermediate queue. HTTP/2 flow control,
cancellation and deadlines bound input consumption, including idle producers.

A live request stream cannot be replayed by a retry layer. Configure the
policy's `clone_request` to return `None` for these streams, or supply a
deliberately replayable source for an application-approved retry. Tower
timeouts and concurrency limits wrap the service future; for server-streaming
and bidirectional calls that future ends at response headers. Use
`Request::set_timeout` or a channel timeout to cover the whole streaming RPC.

## gRPC-Web

Enable the optional `grpc-web` feature to accept HTTP/2 gRPC-Web requests on
the native listener (for older `0.1.0-alpha.2` releases, use an external proxy
to translate gRPC-Web and handle CORS):

```toml
pbrs-grpc = { version = "0.1", features = ["grpc-web"] }
```

With the feature enabled, the server accepts `application/grpc-web`,
`application/grpc-web+proto`, `application/grpc-web-text`, and
`application/grpc-web-text+proto` for unary and server-streaming methods.
Responses encode trailers in the response body as required by gRPC-Web; native
`application/grpc` behavior is unchanged. Client-streaming and bidirectional
browser gRPC-Web calls are rejected with `UNIMPLEMENTED`, matching tonic-web's
browser-facing limits.

The native listener serves HTTP/2. For browser HTTP/1.1, the
[axum co-host example](../examples/axum-cohost/) wraps the Tower adapter in
`tonic_web::GrpcWebLayer` and uses Hyper's automatic connection server;
see the [HTTP/1.1 decision](decisions/http1-grpc-web.md). Native gRPC-Web
preflight denies all origins by default. Allow an origin and opt into automatic
response headers with:

```rust
let config = pbrs_grpc::ServerConfig::new()
    .grpc_web_allow_origin("https://app.example")
    .grpc_web_cors_response_headers(true);
```

Use `grpc_web_allow_any_origin()` only for public APIs that intentionally allow
all browser origins. Without `grpc_web_cors_response_headers(true)`, the
configured policy handles preflight only and leaves response metadata unchanged.
With it, the policy supplies CORS headers for recognized Web response types,
including early errors and deadlines. If the application supplies
`access-control-allow-origin`, it remains authoritative and the server does
not add default exposure. Otherwise, when the server adds an allow-origin
header, it also supplies `access-control-expose-headers: *` unless the
application supplied that header.

A proxy that appends CORS headers can produce invalid duplicate allow-origin
headers when automatic response headers are enabled. Leave the option off, or
configure the proxy to remove or replace upstream headers before adding its
own. Same-origin calls do not require CORS. The native preflight does not emit
`access-control-allow-credentials`, and a wildcard allow-origin cannot be used
with credentials. With Fetch's credentials mode set to `include`,
`access-control-expose-headers: *` names a literal header instead of exposing
all headers. Use a CORS layer or proxy for credentialed preflight and responses.

## Production Capabilities & How-to Guides

The [transport controls guide](guides/transport-controls.md) covers TCP_NODELAY,
idle keepalive and custom connection executors.

The sections below summarize what ships and point to the detailed guides.

<a id="tls"></a>
<a id="unix-domain-sockets"></a>
<a id="in-process-connections"></a>
### 1. Transport security and topologies

- **TLS and mutual TLS (mTLS)**: built-in constructors use rustls, Graviola,
  and WebPKI certificate verification. `ServerTls::from_rustls` and
  `ClientTls::from_rustls` accept application-owned configs, including their
  provider, verifier, certificate resolver, and session policy. Callers manage
  verification, certificate rotation, and session policy in custom configs.
  ALPN `h2` is required. Disabling verification is unsupported.
  Inspect peer certificates through `Rpc::peer_identity`.
  See the [caller-config reference](decisions/caller-rustls-config.md).
- **Unix Domain Sockets (UDS)**: low-latency local inter-process communication (IPC) with `serve_unix_unlink` and peer credentials through `Rpc::peer_cred`.
- **In-process channels (`from_io`)**: in-memory channels using `tokio::io::duplex`. In-process `from_io` connections have no transparent retry.
- **HTTP CONNECT proxy**: TCP dials consult `HTTPS_PROXY` / `NO_PROXY` and tunnel with CONNECT when the target is not bypassed. TLS still runs end-to-end above the tunnel.

See the [production service configuration guide](guides/production-service.md).

<a id="deadlines-and-cancellation"></a>
<a id="connect-timeout"></a>
<a id="wait-for-ready-and-lazy-connect"></a>
<a id="graceful-shutdown"></a>
<a id="connection-age-and-idle"></a>
<a id="serving-several-services"></a>
<a id="compression"></a>
### 2. Lifecycle, deadlines, and routing

- **Timeouts and deadlines**: propagate `grpc-timeout` headers and inspect the remaining budget at runtime.
- **Graceful shutdown**: drain active connections with `Server::serve_with_shutdown` and HTTP/2 `GOAWAY`.
- **Connection age and idle**: recycle connections with `max_connection_age` (plus or minus 10% jitter) and `max_connection_idle`.
- **Name resolution**: `Channel::connect` dials one direct authority (`host:port`). `Channel::connect_uri` opts into resolver targets: `dns:`, `passthrough:`, `ipv4:`, `ipv6:`, `unix:`, and `unix-abstract:`. DNS refresh requires explicit `DnsConfig` bounds. See [how to keep a channel alive through an invalid first DNS config](resolver-contract.md#recovering-from-an-invalid-first-dns-config) on main.
- **Load balancing** defaults to `pick_first` on resolver-managed channels. Use `loadBalancingConfig` to select `round_robin`, `weighted_round_robin`, `ring_hash`, `least_request`, `random_subsetting_experimental`, `priority`, or `outlier_detection`. Least-request and outlier detection cover all four native RPC shapes.
- **Multi-service routing**: serve multiple services on one TCP/TLS listener with `Router`.
- **Compression**: negotiate gzip or deflate; optional `zstd` support requires Rust 1.87.

To steer new requests away from busy backends, supply
`{"loadBalancingConfig":[{"least_request":{"choiceCount":2}}]}` in the
resolver's service config. Each retry counts only while it runs. Direct
connection pools and least-request pickers keep counting an open response
stream until you read its final status or drop it. Call `stream.trailers().await`
to discard unread messages and check the final status.

Outlier detection observes streaming successes and peer or transport errors
once per attempt. Dropping a stream, cancelling locally or failing to produce
input does not count against the backend. The [two-server example](../pbrs-grpc/tests/lb_priority.rs)
uses a resolver and generated clients to test both ejection and local errors.

See the [production service configuration guide](guides/production-service.md).

Select gzip or deflate with `compression_codec(Codec::Gzip)` or
`compression_codec(Codec::Deflate)`. With the optional `zstd` feature,
use `compression_algorithm(CompressionAlgorithm::Zstd)` on `ChannelConfig`
or `ServerConfig`, and enable outbound compression with `send_compressed(true)`.
`send_algorithm()` reports the configured wire preference; servers negotiate
against the peer's accepted codings, so inspect `Response::encoding()` for
the actual response coding. The legacy `send_codec()` getter keeps the last
gzip/deflate selection. Calling `compression_codec` again replaces the current
preference. `Codec` remains exhaustive; `CompressionAlgorithm` is extensible.

<a id="metadata"></a>
<a id="interceptors-and-middleware"></a>
### 3. Interceptors and metadata

- **Interceptors**: attach middleware on the client (`ClientInterceptor`), server inbound path (`Interceptor`), or server outbound path (`ResponseInterceptor`).
- **Metadata**: handle ASCII headers and binary `-bin` trailers.
- **Request overlays and extensions**: set per-request timeouts, user agents, compression, and typed Rust values through `Extensions`.

See the [interceptors and context guide](guides/interceptors.md).

<a id="health-checks"></a>
<a id="reflection"></a>
<a id="keepalive"></a>
<a id="tuning"></a>
<a id="errors-and-status-codes"></a>
<a id="testing"></a>
### 4. Operations, diagnostics, and errors

- **Health checking (`grpc.health.v1`)**: built-in `HealthReporter`, `Check`, `Watch`, and `Health::list`.
- **Server reflection (`grpc.reflection.v1`)**: dynamic service discovery for tools such as `grpcurl`.
- **Channelz (`grpc.channelz.v1`)**: opt into serving `ChannelzService::shared_global()` to expose bounded channel, server, subchannel, socket, and trace snapshots.
- <a id="binary-logging"></a>**Binary logging.** Attach `binlog::BinaryLogger` to a
  `Channel`, `Server`, or `Router`. A message split across buffers still gets
  one entry. `*{m:5}` captures its first five payload bytes and the full length.
  `*{h;m}` removes the byte limits. A numeric header limit is a fresh budget for
  each request header, response header and trailer. For example, `*{h:4}` can
  capture `x=123`. Each key and its emitted value count in full, including a
  masking marker. A pair that does not fit sets `payload_truncated` and leaves
  room for a smaller pair. Received `grpc-trace-bin` stays visible even under
  `*{h:0}`. Binary user metadata is masked by default and credential headers
  are omitted. Native clients record the connected TCP address once on the
  first incoming response header, or on the trailer for a trailers-only reply.
  A CONNECT tunnel records the immediate proxy. A channel built from generic
  I/O leaves the peer address empty. [Capture examples and Java interop](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a16-header-budget-20261207/README.md) ·
  [Retry, hedging and other A16 coverage](grfc.md)
- **OpenTelemetry**: optional `otel` Cargo feature. Install `otel::Metrics` and tracing observers explicitly; without the feature the module compiles out.
- **ORCA** lets backends publish load reports with `OrcaResponseHook`. On resolver channels, `weighted_round_robin` uses per-call reports for all four native RPC shapes, including a peer's error trailers. Streaming reports are advisory. They can be skipped if the picker is busy or the caller cancels or drops the stream before reading its status. Enabling out-of-band reporting replaces per-call updates.
- **Keepalive and sockets**: HTTP/2 PINGs and TCP `SO_KEEPALIVE` with `TCP_NODELAY`.
- **Rich errors**: standard `Code` variants and packed `google.rpc.Status` with `ErrorDetails` on `grpc-status-details-bin`.
- **Authorization**: enforce gRFC A43 JSON policies with `Server::authorization_policy` or `Router::authorization_policy`; audit logging hooks are available through `authz`.

See the [operations and diagnostics guide](guides/operations.md).

<a id="writing-a-service-without-codegen"></a>
### 5. Code generation and migration

- **Custom stubs**: configure native kernel stubs (`emit_kernel_stubs`), Tonic stubs (`emit_tonic_stubs`), or messages only.
- **Prost and Tonic migration**: compare `Parse` / `Serialize` with `prost::Message`.
- **Manual services**: implement raw byte streaming through `Service::call` without codegen.

See the [code generation guide](guides/codegen.md) and [migration guide](guides/migration.md).

<a id="limits-and-the-threat-model"></a>
## Limits and the Threat Model

`pbrs-grpc` uses bounded defaults against common denial-of-service vectors.

| Limit | What it prevents |
|---|---|
| Rapid reset defense | Mitigates HTTP/2 rapid reset abuse (CVE-2023-44487) with `ServerConfig::max_pending_accept_reset_streams`. |
| CONTINUATION flood defense | Caps header lists with `max_header_list_size` (16 KiB default) before unbounded buffers allocate. |
| Message framing limits | Caps inbound messages at 4 MiB by default (`max_decoding_message_size`); oversize messages fail early as `Code::ResourceExhausted`. |
| Concurrency and streams | `ServerConfig::max_concurrent_rpcs` caps in-flight server tasks; overflow is rejected instead of queued without bound. |

## Retries and Resilience

`pbrs-grpc` keeps retry behavior explicit and bounded.

- **Transparent retry**: Each attempt retries at most once and requires proof that the server did not process the request. A hedged attempt does not transparently redial after its response headers commit.
- **Service-config retries.** Attach an A6 document with `Channel::service_config` for backoff, throttling, per-attempt timeouts and server pushback. Unary and server-streaming retries can run before commitment. On a hedged unary, initial response headers select the winner and cancel its siblings. For [client uploads](service-config.md#retrying-a-small-client-upload) and [bidirectional requests](service-config.md#when-a-bidirectional-call-fails), enable retries only when the operation is safe to repeat. Poll the call while producing messages. Keep using the same sender and close it when done. The client sends saved input before new messages. All four shapes share the retry budget. [Native retry and streaming behavior](retry-contract.md)
- **No policy fallback**: without a policy, application retries stay at the call site and should be evaluated with `Code::is_retryable`.
- **In-process bypass**: in-process connections (`from_io`) have no transparent retry.

For state transitions and commitment boundaries, read the
[retry contract](retry-contract.md).

<a id="what-is-not-here"></a>
## What is not here

`pbrs-grpc` deliberately leaves out features that would add control-plane
complexity or unbounded speculation.

- **No xDS control plane**: `xds:///` targets are rejected. Use an L4/L7 proxy or service mesh for xDS-managed routing.
- **No automatic resolver defaults**: plain `host:port` remains direct dialing. Resolver/LB behavior starts only when code calls `Channel::connect_uri` or attaches service config.
- **No always-on observability export**: channelz and binary logging ship, but you must mount the service or attach a logger. OpenTelemetry requires the `otel` feature plus an installed observer.
- **No unbounded speculation**: Hedging ships only as opt-in, `maxAttempts`-bounded unary `hedgingPolicy` (see [Retries and Resilience](#retries-and-resilience)); there is no speculative RPC outside that policy.

For a wider comparison with Tonic and gRPC-Go, see the
[framework comparison guide](guides/comparison.md).
