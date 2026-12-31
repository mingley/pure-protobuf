# Build a gRPC service

`pbrs-grpc` runs clients and servers on Tokio and HTTP/2. Start with a
`.proto` service, implement the generated trait, then reuse a generated
client across calls.

## Quickstart

From the repository root, with `protoc` on your `PATH`, run the
[Greeter](../examples/greeter/README.md).

```sh
cargo run --locked -p pbrs-grpc-example-greeter
cargo test --locked -p pbrs-grpc-example-greeter
```

The binary starts a loopback server, checks all four RPC shapes, drains the
server and prints `hello world`. The tests also exercise health checks,
reflection, interceptors and cancellation.

<a id="installation"></a><a id="protocol-definition-protohelloproto"></a>
<a id="code-generation-buildrs"></a><a id="server-implementation"></a><a id="client-execution"></a>

| To get started | Follow |
| --- | --- |
| Build a new crate | [Install dependencies](../pbrs-grpc/README.md#installation) and [run a separate server and client](../pbrs-grpc/README.md#quickstart). The client prints `Hello, Ada!` |
| Keep Prost messages | [Run native gRPC with the `prost` feature](../examples/tonic-ports/README.md) |
| Keep Tonic transport and middleware | [Generate Tonic stubs with pbrs messages](../protobuf-tonic/README.md) |
| Port Google Rust bindings | [Check experimental kernel coverage](upb.md) and [compare generated APIs](guides/migration.md#3-migrating-from-google-upb-protobuf-4x-crate) |
| Prepare a deployment | [Run the TLS, overload and shutdown recipes](guides/production-service.md) and [review deployment limits](status.md) |

<a id="reading-a-stream"></a><a id="writing-a-stream"></a><a id="client-streaming"></a>

## The four call shapes

| Method | Client sends | Client receives |
| --- | --- | --- |
| [Unary](guides/rpc-shapes.md#2-unary-rpc) | One request | One response |
| [Server streaming](guides/rpc-shapes.md#reading-a-stream) | One request | A stream of replies |
| [Client streaming](guides/rpc-shapes.md#writing-a-stream) | A stream of requests | One response |
| [Bidirectional streaming](guides/rpc-shapes.md#5-bidirectional-streaming-rpc) | A stream of requests | A stream of replies, possibly before the upload ends |

Poll the call while sending. A bounded queue can fill before the first
message reaches the server. For bidirectional calls, read replies concurrently
with the upload. Close the sender when done. Keep reading until
`message().await?` returns `None`, or use `trailers().await?` to discard
unread replies and check the final status.

## Message codecs and Tower integration

Generated messages implement `CodecMessage`. Implement that trait for a
custom wire type, or use [raw services](guides/codegen.md#writing-a-service-without-codegen)
to handle bytes directly.

Enable [`tower`](../pbrs-grpc/README.md#optional-features) to use Tower middleware.

- **Server.** Use `Router::into_tower_service()` to serve gRPC alongside
  REST on the same port. See the [Axum example](../examples/axum-cohost/README.md).
- **Client.** Use `Channel::tower_unary` or `tower_server_streaming` with
  `Request<Req>`. The `tower_client_streaming` and `tower_bidi` adapters take
  `Request<S>` where `S` streams `Result<Req, Status>`. A live upload cannot
  be cloned for Tower retries.

For server streaming and bidirectional calls, the Tower service future
finishes at response headers. Its timeout and concurrency permit end there.
Set `Request::set_timeout` to cover the entire RPC.

## gRPC-Web

Enable `grpc-web` for binary or text requests on the native HTTP/2 listener.
Unary and server-streaming responses carry trailers in the body. Client
streaming and bidirectional calls return `UNIMPLEMENTED`. For HTTP/1.1,
follow the [Axum and tonic-web recipe](../examples/axum-cohost/README.md)
or use a [translating proxy](decisions/http1-grpc-web.md).

Native preflight denies all origins by default. For a cross-origin web app
without credentials, allow its exact origin and enable response headers.

```rust
let config = pbrs_grpc::ServerConfig::new()
    .grpc_web_allow_origin("https://app.example")
    .grpc_web_cors_response_headers(true);
```

Without the last setting the policy handles preflight only. With it, the
server also adds CORS headers to recognized web responses, including errors.
An application-supplied `access-control-allow-origin` takes precedence.
Otherwise the server exposes all headers by default when it allows the
origin. Limit exposed headers if responses contain private metadata.
Use one CORS layer to avoid duplicate headers. For credentialed requests,
handle both preflight and responses at the proxy or middleware layer.

<a id="production-capabilities--how-to-guides"></a><a id="production-capabilities-how-to-guides"></a>

## Deploy a service

<a id="tls"></a><a id="unix-domain-sockets"></a><a id="in-process-connections"></a>

### 1. Transport security and topologies

TLS requires ALPN `h2`. On x86-64 and AArch64 the built-in constructors
use rustls, Graviola and WebPKI certificate verification. For
[application-owned configs](decisions/caller-rustls-config.md), use
`ClientTls::from_rustls` and `ServerTls::from_rustls`. Callers manage
verification, rotation and session policy in custom configs. Disabling
verification is unsupported. A custom config also chooses the crypto
provider. `rustls-graviola` 0.4 encrypts large messages about 2.5 times
faster than the built-in 0.2.1 on x86-64 CPUs with AVX-512 and VAES. It
needs Rust 1.89 and no C compiler. [Authorize mTLS callers](guides/production-service.md#tls)
using the verified `Request::peer_identity`.

For local processes, see [Unix sockets](guides/production-service.md#unix-sockets).
For tests, [pair a server and channel in memory](guides/operations.md#testing).
In-process `from_io` channels have no transparent retry.

<a id="limits-and-the-threat-model"></a>

#### Choose resource limits

By default, inbound messages have a 4 MiB limit before and after
decompression. Connections, total active RPCs and outbound message size
are uncapped. Set `max_concurrent_connections`, `max_concurrent_rpcs`,
`max_encoding_message_size` and a deadline. Budget for handler memory,
queued messages and replay buffers [under slow readers and overload](resource-budgets.md).

Keep the HTTP/2 protections in place. `ServerConfig::max_pending_accept_reset_streams`
limits pending resets during rapid reset attacks. `max_header_list_size`
caps decoded headers. The transport bounds CONTINUATION frames per unfinished header block.

<a id="deadlines-and-cancellation"></a><a id="connect-timeout"></a>
<a id="wait-for-ready-and-lazy-connect"></a><a id="graceful-shutdown"></a>
<a id="connection-age-and-idle"></a><a id="serving-several-services"></a><a id="compression"></a>

### 2. Lifecycle, deadlines, and routing

- Set a [connect timeout and RPC deadline](guides/production-service.md#deadlines).
  The default has no RPC deadline. Include time spent waiting for readiness.
- `Channel::connect` takes a direct `host:port`. Use `Channel::connect_uri` for
  [resolver targets and DNS refresh](resolver-contract.md). Resolver channels
  default to `pick_first`. Select another policy through the resolver's
  [`loadBalancingConfig`](service-config.md#resolver-and-health-settings).
  Attaching method policies to a channel leaves its picker in place.
- For uneven workloads, try `least_request`. Open response streams count
  until final status or drop. The [two-server tests](../pbrs-grpc/tests/lb_priority.rs)
  show how outlier detection treats peer errors and local cancellation.
- Mount services on one `Router`. Choose [compression](guides/production-service.md#compression)
  by payload. On shutdown,
  [withdraw readiness and drain active RPCs](guides/production-service.md#graceful-shutdown)
  within a grace period.

<a id="metadata"></a><a id="interceptors-and-middleware"></a>

### 3. Interceptors and metadata

[Interceptors](guides/interceptors.md) can check authentication before
dispatch or attach metadata. Use `-bin` keys for binary values and
`Extensions` for local typed state. Apply authorization rules with
`Server::authorization_policy` or `Router::authorization_policy`.

<a id="health-checks"></a><a id="reflection"></a><a id="keepalive"></a>
<a id="tuning"></a><a id="errors-and-status-codes"></a><a id="testing"></a>

### 4. Operations, diagnostics, and errors

- [Mount health and reflection](guides/operations.md#health-checks). Restrict
  access to reflection and optional Channelz diagnostics.
- [Tune keepalive](guides/transport-controls.md) with the upstream server's
  PING policy in mind. Use [bounded labels](guides/operations.md#lifecycle-metrics)
  for metrics. OpenTelemetry requires `otel` and an installed observer.
- [Return structured errors](guides/operations.md#status-codes) using
  `Status::from_error_details`. A stream can deliver messages before an error.

For non-200 HTTP responses, the client checks the initial `grpc-status`.
If missing, it [maps the HTTP status](https://github.com/grpc/grpc/blob/master/doc/http-grpc-status-mapping.md)
immediately. A malformed status yields `UNKNOWN`. An initial OK allows normal
decoding. Later error trailers, invalid framing or transport failure can still
fail the call. A non-200 response commits the attempt for retries.

<a id="binary-logging"></a>

Attach `binlog::BinaryLogger` only when needed. Payloads and ASCII metadata
can contain sensitive data. Binary user metadata is masked by default, but
received `grpc-trace-bin` remains visible even with a zero header budget.
A client logs the logical call and selected response. See
[retry and hedging traces](service-config.md#what-does-a-retry-look-like-in-the-log)
and [logging coverage](grfc.md#observability).

<a id="writing-a-service-without-codegen"></a>

### 5. Code generation and migration

[Generate stubs](guides/codegen.md) from schemas or saved descriptors.
[Compare frameworks](guides/comparison.md) for the closest equivalent of
a Tonic or gRPC-Go setting. See the [migration guide](guides/migration.md)
for field access and trait differences.

## Retries and resilience

Transparent retry runs at most once per attempt and requires evidence that
the server did not process the request. Without a configured retry policy,
the application decides whether to retry. `Code::is_retryable` alone cannot
tell you whether a write is safe to repeat.

Use [`Channel::service_config`](service-config.md) for bounded retries on
repeatable operations. All attempts share the deadline. Uploads also need a
[replay budget](service-config.md#budget-replay-storage). Unary hedging can
run attempts concurrently up to `maxAttempts`. The server may execute the
same operation more than once. Check [when responses commit](retry-contract.md)
before enabling either policy.

<a id="what-is-not-here"></a>

## Protocol limits

The native listener requires HTTP/2. Plaintext uses prior knowledge.
`xds:///` targets need the optional `xds` feature. See [xDS routing](guides/xds.md)
for its limits.
See [protocol coverage](grfc.md) for additional compatibility limits.
