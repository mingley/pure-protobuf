# Framework Comparisons: pbrs-grpc, Tonic, and gRPC-Go

Use this guide to compare APIs and migration work. `pbrs-grpc` uses a direct
HTTP/2 transport with explicit resource limits and optional integrations.
[xDS](xds.md) is available with the `xds` feature. See the [benchmark tables](../benchmarks/README.md)
for measured results and the [safety notes](../../pbrs-grpc/src/lib.rs) for
the scope of the runtime’s unsafe code.
The [direct parity audit](../parity.md) records tested counterexamples and
current compatibility checks against tonic 0.14.6 and prost 0.14.4.

## Choose a migration path

Message representation and gRPC transport can change independently. Choose
the first step that fits your application:

| Goal | Generate and use | Start here |
|---|---|---|
| Use pbrs messages in an existing tonic service | `emit_tonic_stubs(true)` with `protobuf-tonic`; retain tonic's transport and middleware | [Tonic integration](migration.md#2-using-pbrs-with-existing-tonic-services) |
| Use the native transport with existing Prost messages | `pbrs::codegen::prost_stubs` with the `pbrs-grpc/prost` feature | [Runnable example ports](../../examples/tonic-ports/README.md) and their [build script](../../examples/tonic-ports/build.rs) |
| Use pbrs messages and native transport with familiar handler signatures | `tonic_compat(true)` with `pbrs_grpc::compat` request and response types | [Native compat recipe](migration.md#tonic-shaped-api-over-the-native-transport) |
| Build a new service with native messages and handlers | Default `pbrs::codegen` output and `pbrs-grpc` | [Greeter example](../../examples/greeter/README.md) |

Generated pbrs messages use accessors and pbrs traits. Plan field-access and
trait changes when replacing Prost messages; the [message migration
example](migration.md#1-migrating-from-prost) shows both APIs. Protobuf wire
compatibility does not make their Rust types interchangeable.

`Config::bytes(paths)` selects `ProtoBytes` storage backed by `bytes::Bytes`
and adds owned shared accessors. The [selected-bytes guide](bytes.md) explains
selector differences and input lifetimes; pbrs retains its accessor-based API.

Once a path works, choose [nested-message storage](codegen.md#owned-nested-message-fields)
for how handlers use the data. Compare your payloads and call shapes with the
[benchmark commands](../benchmarks/running.md) before choosing a performance
profile.

---

## Porting connection and call settings

The first column uses gRPC-Go option names and Tonic builder methods.
Each row gives the closest native API and the behavior to check during migration.

| Peer setting | Native API | Behavior |
|---|---|---|
| `WithAuthority` | `Channel::origin` | Overrides HTTP/2 `:authority`. Configure the TLS verification name separately with `ClientTls`. |
| `WithConnectParams` | `ChannelConfig::connect_timeout` | Bound each dial. A failed static connection redials on demand. `Channel::wait_for_ready` can retry the handshake within the RPC deadline. |
| `WithContextDialer` | `Endpoint::connect_with_redial` | The connector runs again for every reconnect. `connect_with_connector_lazy` waits for the first RPC. `connect_with_connector` and `Channel::from_io` use one connection and cannot reconnect. |
| `WithNoProxy` | `Channel::connect` | TCP dials consult `HTTPS_PROXY` and `NO_PROXY`. Use an explicit connector when the application owns proxy selection. |
| `WithInsecure` | `Channel::connect` | A `host:port` or `http://` target uses cleartext HTTP/2. An `https://` target uses TLS with the public web roots. Use `Channel::connect_tls` for your own roots. |
| `WithIdleTimeout` | `ChannelConfig::max_connection_idle` | Idle time starts after the last outstanding RPC. Long-lived streams count as active. |
| `WithDefaultServiceConfig` | `Channel::service_config` | Attach a parsed service configuration. [Method selection and precedence](../service-config.md) also cover resolver updates. |
| `WithDisableHealthCheck` | `ChannelConfig::health_checking` | Pass `false` to disable client health gating. With the default setting, `healthCheckConfig` on a resolver-managed channel enables the watch. `HealthReporter` publishes server status. |
| `WithMaxCallAttempts` | `ServiceConfig` | Retry and hedging policies cap `maxAttempts` at five, including the first attempt. A proven unprocessed request can also qualify for one transparent retry. |
| `WithDefaultCallOptions` | `Channel::timeout` | Choose typed defaults on a channel clone. `Request` and `Outgoing` can override them for one call. |
| `WithCompressor` | `ChannelConfig::compression_codec` | Choose the codec, then enable outbound compression with `send_compressed`. The default is identity. |
| `WithUnaryInterceptor` | `Channel::intercept` | Client interceptors run before opening the stream and apply to all four call shapes. |
| `WithPerRPCCredentials` | `Channel::call_credentials` | `BearerCredentials` caches and renews a token. Implement `CallCredentials` for anything else. Tokens need a TLS channel. |
| `tls_config_with_verifier` | `ClientTls::from_rustls` | The caller owns the verification policy. `ClientTls::webpki` uses Mozilla roots. |
| `assume_http2` | `ClientTls::ca` | The peer must negotiate HTTP/2 with ALPN, including with a private CA. |
| `client_auth_optional` | `ServerTls::optional_mtls` | Verify a certificate when present. `ServerTls::mtls` requires one. |
| `ServerTlsConfig::timeout` | `ServerConfig::handshake_timeout` | TLS accept and the HTTP/2 preface each get their own budget. The default is 20 seconds per stage. |
| `use_key_log` | `ServerTls::key_log_file` | Key logging is off by default. Enable it only for controlled debugging. Protect `SSLKEYLOGFILE` as secret material. |
| `trace_fn` | `Router::trace_fn` | Returns the `tracing` span in which a call runs. Use `Server::observer` for call lifecycle events. |

## 1. Architecture, Runtime & Concurrency Model

`pbrs-grpc` can limit handler concurrency across connections. Tonic's server
builder applies a separate limit to each connection.

| Capability / Concept | `pbrs-grpc` | `tonic` (Rust) | `grpc-go` (Go) |
|---|---|---|---|
| **Underlying HTTP/2 Stack** | Direct, prior-knowledge `h2` engine | `hyper` + `tower` layers | Internal Go HTTP/2 transport |
| **Executor Model** | Tokio through an internal runtime seam; optional thread-per-core mode | Configurable `SharedExec` | Goroutine per stream / worker pool |
| **Concurrency Limiting** | `ServerConfig::max_concurrent_rpcs` | `Server::concurrency_limit_per_connection` | `grpc.MaxConcurrentStreams` per connection |
| **Load Shedding** | Rejects excess RPCs with `RESOURCE_EXHAUSTED` | `Server::load_shed(true)` returns `RESOURCE_EXHAUSTED` when the service is busy. The default is to buffer. | Application policy |

---

## 2. Transport & Sockets

Use this section to pick a connection path. `pbrs-grpc` supports cleartext
HTTP/2, TLS, mutual TLS (mTLS), Unix sockets, in-process I/O, and env-driven
HTTP CONNECT tunneling.

| Feature | `pbrs-grpc` | `tonic` | `grpc-go` |
|---|---|---|---|
| **Cleartext HTTP/2 (h2c)** | `Channel::connect` with `host:port` or `http://` | `Endpoint::from_static("http://...")` | `insecure.NewCredentials()` |
| **TLS & ALPN** | `ClientTls` / `ServerTls` (ALPN `h2` enforced) | `ClientTlsConfig` / `ServerTlsConfig` | `credentials.NewTLS(...)` |
| **TLS Verification Policy** | Built-in constructors use WebPKI; `from_rustls` retains a caller-owned authentication policy. No skip-verify constructor. | Custom verifier possible | `InsecureSkipVerify` (supported) |
| **Mutual TLS (mTLS)** | `ServerTls::mtls` or `optional_mtls` | `client_auth_optional` supported | Configurable via TLS ClientAuth |
| **Unix Domain Sockets** | `Channel::connect("unix:///path")`, `connect_unix`, `serve_unix_unlink` | `unix://` or a custom connector; `UnixListenerStream` on the server | `unix:///path` resolver |
| **In-Process Channels** | `Channel::from_io` / `Server::serve_connection` | Tower service connector | `bufconn.Listen` / custom dialer |
| **HTTP CONNECT Proxy** | `HTTPS_PROXY` / `NO_PROXY` env tunneling; no per-channel config surface | Hyper HTTP proxy connector | `HTTPS_PROXY` supported by default |

---

## 3. Addressing, Dialing & Connection Management

`pbrs-grpc` dials an explicit authority by default. Resolver-managed channels
are opt-in with `Channel::connect_uri`. The optional `xds` feature adds
[`xds:` targets](xds.md).

| Feature | `pbrs-grpc` | `tonic` | `grpc-go` |
|---|---|---|---|
| **Dial Target Format** | `host:port`, `http://`, `https://` or `unix://`; with `Channel::connect_uri` also `dns:`, `passthrough:`, `ipv4:`, `ipv6:`, `unix:`, `unix-abstract:` | `http://`, `https://` or `unix:` URI | `dns:///`, `passthrough:///`, or `xds:///` |
| **Authority Override** | `Endpoint::origin` (scheme and authority); `Channel::origin` / `FooClient::origin` (authority) | `Endpoint::origin` (also sets scheme) | `WithAuthority` DialOption |
| **Connection Pooling** | `ChannelConfig::connections`; resolver-managed LB subchannels when opted in | Single channel or tower pool | SubConn pool with resolver |
| **Name Resolvers (DNS / xDS)** | Pluggable resolver registry (DNS, static, optional xDS) | Tower resolver / basic DNS | Pluggable resolver registry (DNS, xDS) |
| **Load Balancing** | `pick_first` by default. [Resolver policies](../grpc.md#2-lifecycle-deadlines-and-routing) include round robin, WRR, ring hash, least request, subsetting, priority, outlier detection and [your own](../service-config.md#write-your-own-load-balancing-policy). Native least-request and outlier tracking cover all four RPC shapes. | Tower/service-specific policy | Resolver/LB policy stack |
| **Wait-For-Ready** | `Request::set_wait_for_ready` or a `Channel::wait_for_ready` default | No per-RPC setting. `Endpoint::connect_lazy` defers dialing until first use. | `grpc.WaitForReady` call option |
| **Max Connection Age** | `ServerConfig::max_connection_age` (±10% jitter) | `Server::max_connection_age` and `max_connection_age_grace` | `KeepaliveParams.MaxConnectionAge` |
| **Keepalive PINGs** | `keep_alive_interval` / `keep_alive_timeout` | `http2_keep_alive_interval` | `KeepaliveParams.Time` / `Timeout` |

---

## 4. Middleware, Interceptors & Overlays

Use interceptors for request validation, outbound metadata, and trailer-time
inspection. Use per-RPC overlays when one call needs a different timeout,
compression setting, user-agent, or wait-for-ready behavior.

| Feature | `pbrs-grpc` | `tonic` | `grpc-go` |
|---|---|---|---|
| **Client Interceptor Point** | `ClientInterceptor` (`Outgoing` mutation) | Tower `Layer` or `Interceptor` | `UnaryClientInterceptor` / `StreamClientInterceptor` |
| **Server Inbound Interceptor**| `Interceptor` (`Rpc` validation) | Tower `Layer` or `Interceptor` | `UnaryServerInterceptor` / `StreamServerInterceptor` |
| **Server Outbound Interceptor**| `ResponseInterceptor` (trailer inspection) | Post-service tower layer | Stream wrapper or interceptor return |
| **Per-RPC Overlays** | `Outgoing` / `Request` setters (`timeout`, etc.) | Request extensions or tower context | `CallOption` bag |
| **Context Extensions** | Typed `Extensions` on request & response | `http::Extensions` on request | `context.Context` values |

---

<a id="omissions"></a>
## 5. Resilience, Retries & Explicit Omissions

Retry policies, hedging, and resolver-managed balancing are explicit options.
Current support and limits are listed below.

| Feature area | Current support | Boundary |
|---|---|---|
| **Transparent Retries** | Each attempt has at most one automatic retry, with proof the server did not process the request and before response commitment. | A streaming upload qualifies only when the request headers were never sent. See the [retry contract](../retry-contract.md). |
| **Service-Config Retries** | **Opt-in**: `retryPolicy` via `Channel::service_config` or resolver service config, with attempts, backoff, throttling, per-attempt timeout, pushback, and retry stats. | Works for all four call shapes until ordinary response headers arrive. Uploads replay up to a size limit. Without a policy, retry in your own code with `Code::is_retryable`. |
| **Hedging** | **Opt-in unary**: `hedgingPolicy` caps attempts; no streaming hedging. | Ordinary initial response headers commit the race and cancel competing attempts. See the [retry contract](../retry-contract.md). |
| **xDS Protocol** | **Opt-in**: the `xds` feature adds `xds:///` clients and xDS-configured servers. See the [guide](xds.md). | Session affinity, SPIFFE bundle maps and ring hash endpoint keys are [missing](../grfc.md#known-xds-gaps). |
| **Channelz & Binary Logging** | **Opt-in**: mount `ChannelzService` or attach `BinaryLogger`; optional OTel observers require the `otel` feature. | Binary log caps are optional; full payloads may be logged. Attempt logging is partial; see [gRFC coverage](../grfc.md). |
| **Dynamic Config Reload** | Resolver endpoints and service config can update; authorization has a reloadable provider. | Listener/TLS builder configuration is replaced by constructing new instances. |

## 6. Benchmark fairness (SB-01)

Use only matched benchmark rows for transport comparisons. `rpc-bench` runs
both peers with TCP_NODELAY on, 8 MiB stream and 16 MiB connection windows,
1 MiB frames, 256 streams, fixed windows, and a 16 KiB header list. Those are
the native defaults, and the tonic peer is configured to match them.

Tonic ignores `tcp_nodelay` under `serve_with_incoming`, so the harness sets
it per accepted socket and verifies it with getsockopt. `FAIRNESS {...}`
records store the observed per-endpoint settings, and the harness refuses to
print side-by-side numbers when any endpoint diverges.

Pre-SB-01 tables in `docs/benchmarks.md` ran an unmatched tonic peer and are
superseded.

---

## 7. Feature parity with tonic (TC-08)

This matrix audits tonic 0.14.x's runtime surface from the local
`tonic-0.14.6`, `tonic-health-0.14.6`, `tonic-reflection-0.14.6`,
`tonic-types-0.14.6`, and `tonic-web-0.14.6` sources. The
[`tonic_parity`](../../pbrs-grpc/tests/tonic_parity.rs) tests show the most
common tasks in a few lines each, ending with a TLS greeter that has
authentication, health, reflection and graceful shutdown. Status meanings:

- **Parity**: `pbrs-grpc` has an equivalent runtime capability and test.
- **Partial**: the capability exists but API shape or semantics differ enough
  that a tonic migration may need code or design work.
- **Missing**: no native `pbrs-grpc` equivalent exists.
- **Not applicable**: not a tonic parity surface, or intentionally outside this
  runtime.

### Server builder, routing, and serving

| Tonic surface | `pbrs-grpc` equivalent | Test evidence | Status |
|---|---|---|---|
| `Server::add_service`, `add_optional_service` | [`Server::add_service` / `add_optional_service`](../../pbrs-grpc/src/server/accept.rs), [`Router::add_service` / `add_optional_service`](../../pbrs-grpc/src/server/router.rs) | [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) generated routing; [`tests/reflection.rs`](../../pbrs-grpc/tests/reflection.rs) multi-service routing | **Parity** |
| `serve`, `serve_with_shutdown`, `serve_with_incoming`, `serve_with_incoming_shutdown` | [`serve`, `serve_until_shutdown`, `serve_with_incoming`, `serve_with_incoming_shutdown`](../../pbrs-grpc/src/server/builder.rs) on `Server` and `Router`. As in tonic, any `Stream` of accepted connections works, including `TcpListenerStream`. | [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs) graceful shutdown and cancellation; [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) listener streams with peer addresses and credentials | **Parity** |
| Existing TCP listener, custom incoming, Unix socket, and in-process serving | [`Incoming`](../../pbrs-grpc/src/server/accept.rs), `serve_listener`, `serve_unix*`, [`serve_connection`](../../pbrs-grpc/src/server/accept.rs) | [`tests/serving/incoming.rs`](../../pbrs-grpc/tests/serving/incoming.rs) transport variants; [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs) `unary_all_boundaries_from_io` | **Parity** |
| `tls_config(ServerTlsConfig)` | Pass [`ServerTls::new` / `mtls` / `optional_mtls` / `from_rustls`](../../pbrs-grpc/src/tls.rs) to a [`serve_tls*`](../../pbrs-grpc/src/server/builder.rs) method. ALPN `h2` is required; `key_log_file()` is opt-in for `SSLKEYLOGFILE`. | [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs) TLS/mTLS/optional mTLS/caller configs/key-log opt-in; [`tests/reflection.rs`](../../pbrs-grpc/tests/reflection.rs) TLS reflection | **Parity** with a different call: TLS is an argument when serving, not a builder setting. |
| `tcp_nodelay(bool)` | [`ServerConfig::tcp_nodelay`](../../pbrs-grpc/src/config.rs), server/router and generated native wrappers; defaults to true, including TLS. | [TCP/TLS policy tests](../../pbrs-grpc/tests/transport_policies.rs) | **Parity** for native TCP sockets; caller-owned I/O keeps its own options. |
| `tcp_keepalive`, `tcp_keepalive_interval`, `tcp_keepalive_retries` | [`ServerConfig`](../../pbrs-grpc/src/config.rs) and [`Server`](../../pbrs-grpc/src/server/accept.rs) expose all three. | [`tests/serving/sockets.rs`](../../pbrs-grpc/tests/serving/sockets.rs) socket options and all-shape serving | **Parity** |
| `http2_keepalive_interval`, `http2_keepalive_timeout` | [`ServerConfig::keep_alive_interval` / `keep_alive_timeout`](../../pbrs-grpc/src/config.rs) and server builder methods. | [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs) `h2c_keepalive_still_serves` | **Parity** |
| `initial_stream_window_size`, `initial_connection_window_size` | [`ServerConfig`](../../pbrs-grpc/src/config.rs) and server/router/generated setters. | [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) generated `*_window_size_still_serves_every_shape`; [`tests/resource_bounds.rs`](../../pbrs-grpc/tests/resource_bounds.rs) flow-control bounds | **Parity** |
| `http2_adaptive_window` | [`ServerConfig::adaptive_window(true)`](../../pbrs-grpc/src/config.rs) enables an opt-in BDP-estimating receive-window mode with a configured cap; fixed windows remain the default. | [`tests/adaptive_window.rs`](../../pbrs-grpc/tests/adaptive_window.rs); [`docs/evidence/tc-15-adaptive-window.md`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/tc-15-adaptive-window.md) | **Partial**: not the default; local evidence shows adaptive improves over fixed-small but the earlier 16 MiB fixed windows won on loopback large-payload cells. |
| `max_concurrent_streams`, `max_frame_size`, `max_header_list_size`, `http2_max_pending_accept_reset_streams` | [`ServerConfig`](../../pbrs-grpc/src/config.rs) exposes these and additional local-error/reset-memory defenses. | [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) generated frame/header/window/pending-reset cases; [`tests/hostile.rs`](../../pbrs-grpc/tests/hostile.rs) hostile HTTP/2 caps | **Parity** |
| `concurrency_limit_per_connection` and `load_shed` tower layers | [`ServerConfig::max_concurrent_streams`](../../pbrs-grpc/src/config.rs) caps HTTP/2 streams per connection; [`max_concurrent_rpcs`](../../pbrs-grpc/src/config.rs) rejects excess handler work with `RESOURCE_EXHAUSTED`; optional `tower` wraps [`Router::into_tower_service`](../../pbrs-grpc/src/tower_server.rs) with `ConcurrencyLimitLayer` / `LoadShedLayer`. | [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs) concurrent RPC cap; [`tests/resource_bounds.rs`](../../pbrs-grpc/tests/resource_bounds.rs) overload rejection; [`tests/tower_server.rs`](../../pbrs-grpc/tests/tower_server.rs) Tower router adapter | **Partial**: native caps are fail-fast gRPC status; Tower layers operate around the whole router service, not per generated method. |
| `timeout` | [`ServerConfig::timeout`](../../pbrs-grpc/src/config.rs) limits every RPC. The earlier of it and the client deadline applies, also when one service on a `Router` sets its own. | [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs) deadline/drain tests; [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) router and service timeouts | **Parity** |
| `accept_http1(true)` | Native [`Incoming::Io`](../../pbrs-grpc/src/server/accept.rs) remains prior-knowledge HTTP/2. For HTTP/1.1 gRPC-Web, wrap [`Router::into_tower_service`](../../pbrs-grpc/src/tower_server.rs) in `tonic_web::GrpcWebLayer` and serve it with `hyper_util::server::conn::auto`. See [TC-13](../decisions/http1-grpc-web.md). | [`examples/axum-cohost/tests/grpc_web_http1.rs`](../../examples/axum-cohost/tests/grpc_web_http1.rs) raw HTTP/1.1 gRPC-Web unary proof | **Partial**: recipe parity through Tower/Hyper, not a native `pbrs-grpc` HTTP/1.1 accept API. |
| `layer(...)`, `GreeterServer::with_interceptor` | [`intercept`](../../pbrs-grpc/src/interceptor.rs) covers one service or a whole `Router`. With the `tower` feature, [`Router::into_tower_service`](../../pbrs-grpc/src/tower_server.rs) takes standard Tower layers. | [`tests/serving/middleware.rs`](../../pbrs-grpc/tests/serving/middleware.rs); [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) an interceptor on one of two services; [`tests/tower_server.rs`](../../pbrs-grpc/tests/tower_server.rs) | **Partial**: interceptors run natively. Tower layers work on the whole router, and each request then passes through an extra in-memory HTTP/2 connection. |
| `trace_fn(...)` | [`trace_fn`](../../pbrs-grpc/src/interceptor.rs) on `Router`, `Server` or one service. It gets the `Rpc` and returns the span. Observers, OpenTelemetry and binary logs are separate. | [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) handlers inside and outside a span | **Parity** |

### Endpoint, Channel, dialing, and client overlays

| Tonic surface | `pbrs-grpc` equivalent | Test evidence | Status |
|---|---|---|---|
| `Endpoint::connect`, `connect_lazy`; `Channel::connect`; `GreeterClient::connect("http://...")` | [`Channel::connect`](../../pbrs-grpc/src/client/channel.rs), `connect_with`, `connect_pool`, `connect_lazy`, generated `FooClient::connect*`. All take `host:port` or an `http://`, `https://` or `unix://` URI. | [`tests/serving/connect.rs`](../../pbrs-grpc/tests/serving/connect.rs), [`tests/serving/authority.rs`](../../pbrs-grpc/tests/serving/authority.rs) URIs over TCP, TLS and Unix sockets | **Parity** |
| `Endpoint` built from a URI | [`Endpoint::from_shared` / `from_static`](../../pbrs-grpc/src/client/channel.rs) take the same URIs and have the common builder methods: `timeout`, `connect_timeout`, `tls_config`, `user_agent`, windows, keepalive and TCP options. `with_config` sets the rest. | [`tests/resolver.rs`](../../pbrs-grpc/tests/resolver.rs), [`tests/serving/authority.rs`](../../pbrs-grpc/tests/serving/authority.rs) | **Parity** |
| `timeout` and `connect_timeout` | [`ChannelConfig::timeout`](../../pbrs-grpc/src/config.rs) writes `grpc-timeout`; `connect_timeout` bounds TCP/Unix, TLS, and HTTP/2 SETTINGS. | [`tests/policy_retry.rs`](../../pbrs-grpc/tests/policy_retry.rs), [`tests/retry_safety.rs`](../../pbrs-grpc/tests/retry_safety.rs), [`tests/resolver.rs`](../../pbrs-grpc/tests/resolver.rs) | **Partial**: client timeout is a gRPC deadline, not tonic's outer future timeout. |
| `concurrency_limit`, `rate_limit`, `buffer_size` | [`ChannelConfig::max_concurrent_rpcs`](../../pbrs-grpc/src/config.rs) is a fail-fast in-flight cap; `stream_buffer` controls explicit outbound channels. Optional [`Tower method adapters`](../../pbrs-grpc/src/tower_client.rs) support all four RPC shapes with concurrency, rate and buffer layers. | [`tests/resource_bounds.rs`](../../pbrs-grpc/tests/resource_bounds.rs), [`tests/serving/limits.rs`](../../pbrs-grpc/tests/serving/limits.rs), [`tests/tower_client.rs`](../../pbrs-grpc/tests/tower_client.rs) | **Partial**: layers are opt-in per method. Server-streaming and bidi service futures end at response headers; use native RPC deadlines and caps for the full stream. |
| `tcp_nodelay`, `tcp_keepalive*`, `local_address` | [`ChannelConfig`](../../pbrs-grpc/src/config.rs) exposes TCP_NODELAY, keepalive options and fixed-port binding. [`Endpoint::local_address`](transport-controls.md#select-a-client-source-ip) accepts an optional IP and lets TCP choose the port. | [Native and Tonic IPv4/IPv6 loopback tests](../../pbrs-grpc/tests/transport_policies.rs), [serving tests](../../pbrs-grpc/tests/serving/sockets.rs) | **Parity** for same-family source-IP selection and clearing on native TCP. Balancing takes one shared source configuration. |
| `http2_keep_alive_interval`, `http2_keep_alive_timeout`, `keep_alive_while_idle` | [`ChannelConfig::keep_alive_interval`, `keep_alive_timeout`, `keep_alive_while_idle`](../../pbrs-grpc/src/config.rs); fixed and adaptive windows. | [Keepalive unit tests](../../pbrs-grpc/src/keepalive.rs) use raw HTTP/2 frames and paused clocks. | **Parity with a default difference**: pbrs preserves idle PINGs by default; tonic defaults to false. |
| `initial_stream_window_size`, `initial_connection_window_size`, `max_frame_size`, `http2_max_header_list_size` | [`ChannelConfig`](../../pbrs-grpc/src/config.rs) exposes fixed HTTP/2 window, frame, header list, HPACK table, reset-memory, and tiny-DATA budgets. | [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) generated channel/window/frame coverage; [`tests/hostile.rs`](../../pbrs-grpc/tests/hostile.rs) protocol defenses | **Parity** |
| `http2_adaptive_window` | [`ChannelConfig::adaptive_window(true)`](../../pbrs-grpc/src/config.rs) enables the same opt-in BDP-estimating receive-window mode for client connections; fixed windows remain the default. | [`tests/adaptive_window.rs`](../../pbrs-grpc/tests/adaptive_window.rs); [`docs/evidence/tc-15-adaptive-window.md`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/tc-15-adaptive-window.md) | **Partial**: not the default; BDP pings share the h2 user `PingPong` with keepalive, but local measurements do not justify replacing the fixed defaults. |
| `user_agent`, `origin` | [`Channel::user_agent`](../../pbrs-grpc/src/client/channel.rs) prefixes the kernel UA; `Endpoint::origin(Uri)` sets logical scheme/authority; `Channel::origin` replaces authority on a connected clone. Transport security stays separate. | [`tests/endpoint_origin.rs`](../../pbrs-grpc/tests/endpoint_origin.rs) compares Tonic and native request URIs, TLS/SNI, clones and all call shapes; [`tests/serving/user_agent.rs`](../../pbrs-grpc/tests/serving/user_agent.rs) covers user agents. | **Supported for direct and balanced endpoints**. See [request origin](transport-controls.md#request-origin-and-dial-target). |
| `tls_config` | [`ClientTls::webpki`, `webpki_mtls`, `ca`, `ca_mtls`, `from_rustls`, optional `native_roots`, and `key_log_file`](../../pbrs-grpc/src/tls.rs) with `Channel::connect_tls*` or `Endpoint::tls_config`. | [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs), [`tests/resolver.rs`](../../pbrs-grpc/tests/resolver.rs) TLS URI failover; `native-roots` is covered by the dependency audit | **Partial**: caller configs support custom verification; no `assume_http2`, and ALPN `h2` is required. |
| `connect_with_connector`, `connect_with_connector_lazy` | [`Endpoint::connect_with_redial` and `connect_with_connector_lazy`](../../pbrs-grpc/src/client/channel.rs) take a closure that returns connected IO and call it again after a disconnect. `connect_with_connector` takes a one-shot closure. | [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) reconnects and connector errors; [`tests/resolver.rs`](../../pbrs-grpc/tests/resolver.rs) | **Parity**. The closure returns Tokio IO, so no `TokioIo` wrapper is needed. |
| `balance_list`, `balance_channel` | [`Endpoint::balance_list`](../../pbrs-grpc/src/client/channel.rs) for a fixed list and `Endpoint::balance_keyed` to insert and remove endpoints by key, starting empty. `Endpoint::balance_channel` follows a watched list. Each endpoint keeps its own executor and origin. | [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) endpoints that come and go; [`tests/balance_executors.rs`](../../pbrs-grpc/tests/balance_executors.rs) executors and authority | **Partial**: plaintext endpoints only, with one shared connection configuration. For balanced TLS, use [`Channel::connect_tls_uri`](../../pbrs-grpc/src/client/channel.rs) with a resolver. |
| `executor` | [`Endpoint::executor`](../../pbrs-grpc/src/client/channel.rs), static/watched URI-keyed balance helpers, Server/Router/generated builders, and connected-I/O constructor. | [Custom executor tests](../../pbrs-grpc/tests/custom_executor.rs) cover all shapes, redial, drop, panic and drain; [balanced executor tests](../../pbrs-grpc/tests/balance_executors.rs) cover independent endpoint schedulers and replacement. | **Partial**: connection drivers and inline handlers use the executor; Tokio I/O/helper tasks remain. |

### Envelopes, metadata, status, streaming, compression, and codecs

| Tonic surface | `pbrs-grpc` equivalent | Test evidence | Status |
|---|---|---|---|
| `Request<T>` / `Response<T>` body, metadata, extensions, parts | [`Request`](../../pbrs-grpc/src/request.rs), [`Response`](../../pbrs-grpc/src/request.rs), `Parts`, `ResponseParts`, and re-exported `http::Extensions`. | [`tests/rpc.rs`](../../pbrs-grpc/tests/rpc.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs), [`tests/gaps.rs`](../../pbrs-grpc/tests/gaps.rs) | **Parity** |
| Request connection facts: `remote_addr`, peer certs, typed connect info | [`Rpc::remote_addr`, `local_addr`, `peer_identity`, `peer_cred`, `scheme`, `authority`](../../pbrs-grpc/src/server/rpc.rs) are stamped onto [`Request`](../../pbrs-grpc/src/request.rs). Tonic-shaped `TcpConnectInfo`, `UdsConnectInfo`, and `TlsConnectInfo` are also inserted into request extensions. | [`tests/serving/incoming.rs`](../../pbrs-grpc/tests/serving/incoming.rs), [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs), [`tests/connect_info.rs`](../../pbrs-grpc/tests/connect_info.rs) | **Parity** |
| `MetadataMap`, ASCII/binary keys | [`Metadata`](../../pbrs-grpc/src/metadata.rs) / `MetadataMap` supports repeated ASCII keys and base64 `-bin` keys with reserved-key filtering. | [`tests/serving/client_metadata.rs`](../../pbrs-grpc/tests/serving/client_metadata.rs) metadata and hop-by-hop rejection; [`tests/hostile.rs`](../../pbrs-grpc/tests/hostile.rs) bad metadata encodings | **Partial**: pbrs reads do not enforce the `-bin` suffix; tonic typed keys reject the other kind. |
| `Request::set_timeout`, `Endpoint::user_agent`, client `send_compressed` | [`Request::set_timeout`, `set_user_agent`, `set_compress`](../../pbrs-grpc/src/request.rs) and [`Outgoing`](../../pbrs-grpc/src/request.rs) for client interceptors. `Request::set_wait_for_ready` also controls readiness per RPC. | [`tests/resolver.rs`](../../pbrs-grpc/tests/resolver.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs), [`tests/serving/deadlines.rs`](../../pbrs-grpc/tests/serving/deadlines.rs) | **Parity** |
| `Status`, `Code`, details, source, and transport error mapping | [`Status`](../../pbrs-grpc/src/status.rs) carries code/message/metadata/details/source. `from_error`, `From<io::Error>`, `from_header_map`, `add_header` and `into_http` match tonic. HTTP/2 and I/O mappings attach causes and retry evidence. | [`tests/rpc.rs`](../../pbrs-grpc/tests/rpc.rs) status/details; [`tests/retry_safety.rs`](../../pbrs-grpc/tests/retry_safety.rs) transport mapping; [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) HTTP round trip | **Parity** |
| `Streaming<T>` and `impl Stream` requests | [`Streaming`](../../pbrs-grpc/src/stream.rs) is a `Stream`. Build one with `from_stream`, `from_messages` or `channel`. A client uploads through `StreamSender`; `send_all` sends a whole stream. | [`tests/rpc.rs`](../../pbrs-grpc/tests/rpc.rs) all four shapes; [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs) stream cancellation/shutdown; [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) uploads from a stream | **Parity** |
| Client and server interceptors | [`Channel::intercept`](../../pbrs-grpc/src/client/channel.rs), server/router/service [`intercept`](../../pbrs-grpc/src/server/accept.rs), and response interceptors. | [`tests/serving/middleware.rs`](../../pbrs-grpc/tests/serving/middleware.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs), [`tests/reflection.rs`](../../pbrs-grpc/tests/reflection.rs) | **Parity** for interceptor hooks; optional Tower adapters support whole-router and unary-client layers as described above. |
| Compression codings: gzip, deflate, zstd | [`compression::Codec`](../../pbrs-grpc/src/compression/mod.rs) supports gzip and deflate by default, plus optional zstd with the `zstd` feature. | [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs) gzip all shapes; [`tests/compression.rs`](../../pbrs-grpc/tests/compression.rs) zstd C-peer interop and RPC negotiation; [`tests/hostile.rs`](../../pbrs-grpc/tests/hostile.rs) gzip/deflate/zstd hostile inputs; [`tests/resource_bounds.rs`](../../pbrs-grpc/tests/resource_bounds.rs) compression bounds | **Parity** |
| `send_compressed`, `accept_compressed`, max decoding/encoding message size, per service | The same setters exist on servers, channels and generated types, with `Request`/`Response` overrides. To give one service on a `Router` its own values, mount `Server::new(GreeterServer::new(g)).max_decoding_message_size(n)`. | [`tests/message_size.rs`](../../pbrs-grpc/tests/message_size.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs); [`tests/tonic_parity.rs`](../../pbrs-grpc/tests/tonic_parity.rs) limits, compression, timeout and caps per service | **Parity**, except that setters on a bare `GreeterServer` do not reach the `Router` it is mounted on. Wrap it in `Server::new` as shown. |
| Generic `Codec`, `Encoder`, and `Decoder` customization | [`CodecMessage`](../../pbrs-grpc/src/codec.rs) is the native message seam. pbrs messages use the fast blanket impl; custom message families can implement it directly, and the optional `prost` feature supplies a prost wrapper. | [`tests/codec_generic.rs`](../../pbrs-grpc/tests/codec_generic.rs), [`tests/prost_codec.rs`](../../pbrs-grpc/tests/prost_codec.rs), [`protobuf-tonic/tests`](../../protobuf-tonic/tests) | **Parity** for native transport customization; API shape differs from tonic's `Codec` trait. |

### Ecosystem services, protocols, TLS, UDS, and shutdown

| Tonic surface | `pbrs-grpc` equivalent | Test evidence | Status |
|---|---|---|---|
| `tonic-health` | [`pbrs_grpc::health`](../../pbrs-grpc/src/health.rs) provides generated health service plus reporter. | [`tests/health.rs`](../../pbrs-grpc/tests/health.rs), [`tests/lb_health.rs`](../../pbrs-grpc/tests/lb_health.rs) | **Parity** |
| `tonic-reflection` v1 and v1alpha | [`pbrs_grpc::reflection`](../../pbrs-grpc/src/reflection.rs) serves v1 and a `grpc.reflection.v1alpha.ServerReflection` service using the wire-compatible reflection message layout. | [`tests/reflection.rs`](../../pbrs-grpc/tests/reflection.rs) service list/file lookup and v1alpha routing | **Parity** |
| `tonic-types` richer error model | [`pb::ErrorDetails`](../../pbrs-grpc/src/pb.rs), `Any`, `google.rpc.Status`, and [`Status::from_error_details`](../../pbrs-grpc/src/status.rs). | [`tests/rpc.rs`](../../pbrs-grpc/tests/rpc.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) typed error details on all call shapes | **Parity** |
| `tonic-web` / gRPC-Web | Optional `grpc-web` feature serves binary and text gRPC-Web over the existing HTTP/2 transport for unary and server-streaming methods, with body-encoded trailers and explicit CORS preflight policy. HTTP/1.1 gRPC-Web is also available as a Tower/Hyper recipe by wrapping `Router::into_tower_service()` in `tonic_web::GrpcWebLayer`; there is still no native `pbrs-grpc` HTTP/1.1 accept loop. | [`tests/grpc_web.rs`](../../pbrs-grpc/tests/grpc_web.rs); tonic-web peer in [`tests/interop/tonic`](../../tests/interop/tonic/); [`examples/axum-cohost/tests/grpc_web_http1.rs`](../../examples/axum-cohost/tests/grpc_web_http1.rs) | **Partial**: HTTP/2 gRPC-Web parity for supported browser call shapes; HTTP/1.1 remains a Tower/Hyper recipe. |
| Connect protocol | Not a tonic runtime surface; tonic does not ship Connect support. TC-09 recommends keeping it outside the native parity track. | No `pbrs-grpc` test because this is out of scope. | **Not applicable** |
| TLS roots, SNI/domain override, ALPN, identity/mTLS | [`ClientTls`](../../pbrs-grpc/src/tls.rs) supports WebPKI roots, optional native OS roots, caller CA bundles, SNI/domain override, client identity, mTLS, opt-in key logging, and mandatory ALPN `h2`; both TLS wrappers accept caller-owned rustls configs. | [`tests/tls.rs`](../../pbrs-grpc/tests/tls.rs), [`tests/caller_rustls.rs`](../../pbrs-grpc/tests/caller_rustls.rs), [`tests/interop_cli.rs`](../../pbrs-grpc/tests/interop_cli.rs) TLS flag validation; `native-roots` dependency audit | **Partial**: callers own custom authentication policy; no skip-verify constructor or `assume_http2`. |
| Unix domain sockets | [`Channel::connect_unix*`](../../pbrs-grpc/src/client/channel.rs), [`Server::serve_unix*`](../../pbrs-grpc/src/server/accept.rs), Unix resolver targets, and `PeerCred`. | [`tests/serving/sockets.rs`](../../pbrs-grpc/tests/serving/sockets.rs), [`tests/reflection.rs`](../../pbrs-grpc/tests/reflection.rs), [`tests/health.rs`](../../pbrs-grpc/tests/health.rs), [`tests/codegen.rs`](../../pbrs-grpc/tests/codegen.rs) | **Parity** |
| Graceful shutdown | [`serve_until_shutdown`, `serve_with_shutdown`, `serve_with_incoming_shutdown`](../../pbrs-grpc/src/server/accept.rs) and router/Unix/TLS variants drain in-flight RPCs and refuse new work. | [`tests/lifecycle.rs`](../../pbrs-grpc/tests/lifecycle.rs), [`tests/resource_bounds.rs`](../../pbrs-grpc/tests/resource_bounds.rs) | **Parity** |

### Example migration proof (TC-07)

| Tonic public example | `pbrs-grpc` adoption proof | Status |
|---|---|---|
| Helloworld, RouteGuide, streaming, interceptor | [`examples/tonic-ports`](../../examples/tonic-ports/) runs each example in-process for tonic-shaped native stubs and prost messages over native transport. | **Parity proof** for the covered example behavior; RouteGuide and streaming use deterministic finite inputs for tests. |
| Health and reflection | [`examples/tonic-ports`](../../examples/tonic-ports/) mounts native health/reflection next to both tonic_compat and prost-native Greeter services. | **Parity proof** for the standard services; clients use pbrs-grpc health/reflection clients rather than grpcurl. |
| TLS and UDS | [`examples/tonic-ports`](../../examples/tonic-ports/) runs TLS with repo test fixtures and Unix sockets on Unix for both adoption paths. | **Parity proof** for verified TLS and UDS. TLS intentionally keeps no skip/custom-verifier equivalent. |
| Compression | [`examples/tonic-ports`](../../examples/tonic-ports/) proves gzip on both adoption paths and zstd when built with `--features zstd`. | **Parity proof** for gzip; zstd is extra native coverage because tonic has no public zstd example. |
| Richer error details | The [ported Tonic example](../../examples/tonic-ports/) uses `BadRequest`, `Help` and `LocalizedMessage`. Native typed access rejects inconsistent status codes. The [grpcio comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-rich-status-20261207/README.md) records absent and empty trailers, malformed details and different packed text. | **Tested** for the example and eight unary response cases. Python's optional typed helper also checks the message text. |
| Load-balance and dynamic load-balance examples | [`examples/tonic-ports`](../../examples/tonic-ports/) uses resolver-managed balancing. `Endpoint::balance_list` and `balance_channel` also ship; the latter consumes a watched full endpoint list. | **Parity proof** for plaintext endpoints. `Endpoint::balance_keyed` covers the keyed updates of the dynamic example. |
| Custom JSON codec, tracing, authentication, cancellation, h2c, and Tower examples | [`examples/tonic-ports`](../../examples/tonic-ports/) includes executable ports using `CodecMessage`, `LifecycleObserver`, native interceptors, request cancellation, prior-knowledge h2c, and Tower client layers. | **Parity proof** for native equivalents; h2c through an HTTP/1.1 Upgrade is unsupported. |
| Cross-stack example interop | [`tests/interop/tonic`](../../tests/interop/tonic/) runs original tonic clients against pbrs servers and pbrs clients against original tonic servers for helloworld, routeguide all four shapes, streaming, compression, and richer error details. Compression includes pbrs gzip upload to tonic when the tonic service enables `accept_compressed(Gzip)`, plus the default-tonic rejection path (`UNIMPLEMENTED`) when it does not. | **Interop proof** for the minimum TC-22 example set. |
| gRPC-Web | Native HTTP/2 support ships behind `grpc-web`; [axum co-host](../../examples/axum-cohost/README.md) demonstrates HTTP/1.1 through Tower/Hyper. | **Partial**: no native HTTP/1.1 listener. |

### Build tool

`pbrs::codegen::Config` covers the `tonic_prost_build` options for modules,
attributes, storage, comments, includes and stubs. These have no equivalent:

| `tonic_prost_build` | Instead |
|---|---|
| `trait_attribute`, `service_generator` | None. |
| `emit_package(false)` | Declare a `package` in the `.proto` file. |
| `build_transport(false)` | Generated stubs always include `connect` and `serve`. |
| `skip_protoc_run`, `compile_fds` | `compile_descriptor_set` reads a set you built yourself. |
