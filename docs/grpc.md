# Build gRPC services with pbrs-grpc

`pbrs-grpc` is a gRPC server and client for Rust. It runs on Tokio and HTTP/2.
Use this page to find the guide for your task and to learn the rules that
apply to every service.

## On this page

- [What you get](#what-you-get)
- [Start here](#start-here)
- [Find a guide by task](#find-a-guide-by-task)
- [Rules for every service](#rules-for-every-service)
- [Tower and custom codecs](#tower-and-custom-codecs)
- [gRPC-Web](#grpc-web)
- [Protocol limits](#protocol-limits)

## What you get

- **All four call shapes**, with generated clients and server traits.
- **Transport security**: TLS and mutual TLS, plus Unix sockets and in-memory
  connections for local use.
- **Limits you choose** for connections, calls, messages, headers and queues.
- **Failure handling**: deadlines, cancellation, retries, hedging and graceful
  shutdown.
- **Operations**: health checks, reflection, metrics, traces and binary logs.
- **Name resolution and load balancing**, with optional xDS routing.

Several integrations are opt-in Cargo features, including `prost`, `tower`,
`tonic`, `grpc-web`, `otel`, `zstd` and `xds`. See the
[feature list](../pbrs-grpc/README.md#optional-features).

For measured results against Tonic, including the losses, see the
[benchmarks](benchmarks/README.md).

<a id="quickstart"></a><a id="installation"></a><a id="protocol-definition-protohelloproto"></a>
<a id="code-generation-buildrs"></a><a id="server-implementation"></a><a id="client-execution"></a>

## Start here

| Your situation | Follow |
| --- | --- |
| New to the project | [Build your first server and client](guides/first-service.md) |
| On Tonic, and want to keep it | [Make a Tonic service faster](guides/tonic.md) |
| On Prost messages | [Run native gRPC with the `prost` feature](../examples/tonic-ports/README.md) |
| Moving from Tonic or gRPC-Go | [Compare the settings](guides/comparison.md) |

To see a complete service before writing one, run the
[Greeter example](../examples/greeter/README.md) from the repository root with
`protoc` on your `PATH`:

```sh
cargo run --locked -p pbrs-grpc-example-greeter
```

It starts a loopback server, makes all four kinds of call, drains the server
and prints `hello world`.

## Find a guide by task

<a id="reading-a-stream"></a><a id="writing-a-stream"></a><a id="client-streaming"></a>
<a id="the-four-call-shapes"></a><a id="5-code-generation-and-migration"></a>
<a id="writing-a-service-without-codegen"></a>

### Build

- [Implement unary and streaming methods](guides/rpc-shapes.md)
- [Generate clients and servers](guides/codegen.md) from a schema or a saved descriptor set
- [Write a service without generated code](guides/codegen.md#write-a-service-without-generated-stubs)
- [Test a service in memory](guides/operations.md#testing)

<a id="3-interceptors-and-metadata"></a><a id="metadata"></a><a id="interceptors-and-middleware"></a>
<a id="unix-domain-sockets"></a><a id="in-process-connections"></a>

### Secure

- [Turn on TLS or mutual TLS](guides/production-service.md#tls)
- [Send credentials and check them](guides/interceptors.md)
- [Allow or deny calls by method](guides/interceptors.md#authorize-calls-with-a-policy)
- [Replace a certificate](guides/operations.md#credential-refresh)
- [Use Unix sockets](guides/production-service.md#unix-sockets) between local processes

<a id="deploy-a-service"></a><a id="production-capabilities--how-to-guides"></a>
<a id="production-capabilities-how-to-guides"></a>

### Limit

- [Choose settings before going live](guides/production-service.md#choose-your-settings)
- [Budget memory for slow readers and overload](resource-budgets.md)
- [Compress messages](guides/production-service.md#compression)

<a id="4-operations-diagnostics-and-errors"></a><a id="health-checks"></a><a id="reflection"></a>
<a id="errors-and-status-codes"></a><a id="testing"></a>

### Observe

- [Report health](guides/operations.md#health-checks)
- [Return structured errors](guides/operations.md#status-codes)
- [Export metrics](guides/operations.md#lifecycle-metrics) and [traces](guides/operations.md#trace-calls)
- [Let `grpcurl` discover your services](guides/operations.md#reflection)

<a id="2-lifecycle-deadlines-and-routing"></a><a id="serving-several-services"></a>

### Route

- [Resolve names and refresh DNS](resolver-contract.md)
- [Set method timeouts, retries and load balancing](service-config.md)
- [Balance across a list of endpoints](guides/transport-controls.md#balance-across-a-list-of-endpoints)
- [Take routes from an xDS control plane](guides/xds.md)

<a id="keepalive"></a><a id="tuning"></a><a id="connection-age-and-idle"></a>

### Tune

- [Keep idle connections alive](guides/transport-controls.md#keep-connections-alive)
- [Use more connections or cores](guides/transport-controls.md#use-more-connections-or-cores)
- [Choose the source IP, authority or runtime](guides/transport-controls.md)

## Rules for every service

<a id="limits-and-the-threat-model"></a><a id="choose-resource-limits"></a>

### Set limits yourself

Incoming messages are limited to 4 MiB, both before and after decompression.
Connections, active calls and outgoing message size have no limit until you
set `max_concurrent_connections`, `max_concurrent_rpcs` and
`max_encoding_message_size`.

Keep the HTTP/2 protections in place. `ServerConfig::max_pending_accept_reset_streams`
limits pending resets during rapid reset attacks. `max_header_list_size` caps
decoded headers. The transport also bounds the CONTINUATION frames in one
unfinished header block.

<a id="deadlines-and-cancellation"></a><a id="connect-timeout"></a>
<a id="wait-for-ready-and-lazy-connect"></a>

### Give every call a deadline

There is no default deadline. Set one with `Request::set_timeout`, or set a
default on the channel and on the server. The connect timeout covers dialing
only. A call that waits for a connection is still bounded only by its deadline.

Dropping an unfinished call or response stream cancels it.

### Read streams to the end

Poll the call while you send. The upload queue is bounded, so it can fill
before the first message reaches the server. In a bidirectional call, read
replies while you upload.

A stream can deliver messages and then fail. Read until `message().await?`
returns `None`, or call `trailers().await?` to discard unread replies and
check the final status.

<a id="tls"></a><a id="1-transport-security-and-topologies"></a>

### Verify the peer, then authorize the caller

TLS requires ALPN `h2`. On x86-64 and AArch64, the built-in constructors use
rustls, Graviola and WebPKI certificate verification.

On other targets, or to control certificates yourself, supply
[application-owned configs](decisions/caller-rustls-config.md) through
`ClientTls::from_rustls` and `ServerTls::from_rustls`. Callers manage
verification, rotation and session policy in custom configs. Disabling
verification is unsupported. The [TLS guide](guides/tls.md) covers certificates
that change, SPIFFE and revocation.

A custom config also chooses the crypto provider. `rustls-graviola` 0.4 encrypts
large messages about 2.5 times faster than the built-in 0.2.1 on x86-64 CPUs
with AVX-512 and VAES. It needs Rust 1.89 and no C compiler.

A verified client certificate says who the caller is. It does not say what the
caller may do. Check `Request::peer_identity`, or attach an
[authorization policy](guides/interceptors.md#authorize-calls-with-a-policy).

<a id="retries-and-resilience"></a>

### Assume a failed call may have run

Transparent retry runs at most once per attempt. It needs evidence that the
server did not process the request. Channels made with `from_io` have no
transparent retry, because they have no address to dial again.

Every other retry is your decision. `Code::is_retryable` cannot tell you
whether a write is safe to repeat. For operations that are, use
[`Channel::service_config`](service-config.md) to set bounded retries or
hedging. The server may run the same operation more than once, so give writes
a request ID and deduplicate on the server. See
[when a call can no longer retry](retry-contract.md).

<a id="graceful-shutdown"></a>

### Drain before you exit

Mark the service as not ready, wait for your load balancer to notice, then
shut down with a grace period. Readiness alone does not stop new calls. See
[shut down gracefully](guides/production-service.md#graceful-shutdown).

### Know how HTTP errors appear

A proxy can answer with an HTTP error instead of a gRPC status. The client
uses `grpc-status` when the response has one. Otherwise it
[maps the HTTP status](https://github.com/grpc/grpc/blob/master/doc/http-grpc-status-mapping.md)
to a gRPC code. A malformed `grpc-status` becomes `UNKNOWN`. A non-200 response
also ends retries for that call.

<a id="binary-logging"></a>

### Treat diagnostics as sensitive

Reflection shows your schema, and channelz shows connections. Expose both only
to operators.

A `binlog::BinaryLogger` records payloads and metadata, which can hold private
data. Binary metadata from users is masked by default, but a received
`grpc-trace-bin` stays visible. See
[how a retry looks in the log](service-config.md#what-does-a-retry-look-like-in-the-log).

<a id="message-codecs-and-tower-integration"></a>

## Tower and custom codecs

Enable the `tower` feature to use Tower middleware.

- **Server layers.** `Router::layer` wraps every service, and
  `ServiceExt::layer` wraps one. The layers run on the native server:

  ```rust
  use pbrs_grpc::{Router, Service, ServiceExt};
  use std::time::Duration;
  use tower::ServiceBuilder;

  fn routes(orders: impl Service, health: impl Service) -> Router {
      let limits = ServiceBuilder::new()
          .load_shed()
          .concurrency_limit(64)
          .timeout(Duration::from_secs(5));
      Router::new()
          .add_service(orders.layer(limits))
          .add_service(health)
  }
  ```

  Layers see HTTP requests and responses. Each call takes an extra in-memory
  HTTP/2 stream, so prefer [interceptors](guides/interceptors.md) where they
  are enough.
- **Shared port.** `Router::into_tower_service()` serves gRPC next to REST on one
  port. See the [Axum example](../examples/axum-cohost/README.md).
- **Client.** `Channel::tower_unary` and `tower_server_streaming` take a
  `Request<Req>`. `tower_client_streaming` and `tower_bidi` take a
  `Request<S>`, where `S` streams `Result<Req, Status>`. A live upload cannot
  be cloned, so Tower cannot retry it.

For calls that stream responses, the Tower future finishes when the response
headers arrive. A Tower timeout or concurrency permit ends there too. Use
`Request::set_timeout` to cover the whole call.

Generated messages implement `CodecMessage`. Implement that trait to send your
own wire type.

## gRPC-Web

Enable `grpc-web` to accept binary and text gRPC-Web requests on the native
HTTP/2 listener. Unary and server-streaming calls work. Client-streaming and
bidirectional calls return `UNIMPLEMENTED`.

Browsers that use HTTP/1.1 need a translator in front. Follow the
[Axum and tonic-web recipe](../examples/axum-cohost/README.md) or use a
[translating proxy](decisions/http1-grpc-web.md).

Cross-origin preflight requests are denied by default. For a web app without
credentials, allow its exact origin and enable response headers:

```rust
let config = pbrs_grpc::ServerConfig::new()
    .grpc_web_allow_origin("https://app.example")
    .grpc_web_cors_response_headers(true);
```

Without the last setting, the policy answers preflight requests only. With it,
the server also adds CORS headers to web responses, including errors.

- An `access-control-allow-origin` header set by your application wins.
- The server exposes all response headers to an allowed origin by default.
  Limit them if responses carry private metadata.
- Use one CORS layer. Two layers produce duplicate headers.
- For credentialed requests, handle preflight and responses in a proxy or in
  middleware.

<a id="what-is-not-here"></a>

## Protocol limits

The native listener speaks HTTP/2 only. Plaintext connections must start with
HTTP/2 directly (prior knowledge). `xds:///` targets need the `xds` feature.
See [gRPC protocol coverage](grfc.md) for what is and is not implemented, and
[compatibility and deployment](status.md) before you rely on an edge case.

<a id="compression"></a>

## Next steps

- [Build your first server and client](guides/first-service.md)
- [Prepare a service for production](guides/production-service.md)
- [Compare settings with Tonic and gRPC-Go](guides/comparison.md)
