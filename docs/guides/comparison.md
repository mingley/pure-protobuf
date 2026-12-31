# Compare pbrs-grpc, Tonic and gRPC-Go

This page helps you choose a crate. It covers which one fits your situation,
what each framework includes, and what `pbrs-grpc` still lacks.

**On this page**

- [Which crate fits](#choose-a-migration-path)
- [Features side by side](#features-side-by-side)
- [What pbrs-grpc lacks](#omissions)
- [Performance](#performance)
- [Porting connection and call settings](#porting-connection-and-call-settings)

<a id="choose-a-migration-path"></a>

## Which crate fits

Messages and transport are separate choices. You can change one and keep the
other.

| Your situation | Use | Start here |
| --- | --- | --- |
| You run Tonic and want to keep it and its Prost messages | `protobuf-tonic-build` with `protobuf-tonic` | [Change the build](tonic.md#keep-your-prost-messages) |
| You run Tonic and can change the messages | `pbrs` with `protobuf-tonic` | [Switch to pbrs messages](tonic.md#switch-to-pbrs-messages) |
| You run Tonic and want a different server or client | `pbrs-grpc` with Tonic-shaped stubs | [From Tonic to pbrs-grpc](migration.md#from-tonic-to-pbrs-grpc) |
| You want a different transport and your code depends on Prost messages | `pbrs-grpc` with the `prost` feature | [Keep your Prost messages](migration.md#keep-your-prost-messages) |
| You are starting a new service | `pbrs` and `pbrs-grpc` | [Your first service](first-service.md) |
| You only need Protobuf | `pbrs` | [Your first message](first-message.md) |

Stay on Tonic when you need HTTP/1.1, depend on crates built for Tonic, or
want a transport with a longer production record. You can still use pbrs
messages there.

Generated pbrs messages have accessor methods instead of public fields, and
they do not implement `prost::Message`. The wire format is the same, so
services can move one at a time.
[See both APIs](migration.md#from-prost).

<a id="1-architecture-runtime--concurrency-model"></a>
<a id="2-transport--sockets"></a>
<a id="3-addressing-dialing--connection-management"></a>
<a id="4-middleware-interceptors--overlays"></a>

## Features side by side

The Tonic column describes Tonic 0.14.6 with its companion crates. "Opt-in"
means a Cargo feature or an explicit setting.

### Calls and messages

| Feature | pbrs-grpc | Tonic | gRPC-Go |
| --- | --- | --- | --- |
| Four call shapes | Yes | Yes | Yes |
| Messages | pbrs, Prost, custom | Prost, pbrs, custom | Go Protobuf, custom |
| Compression | gzip, deflate, zstd (opt-in) | gzip, deflate, zstd (opt-in) | gzip, custom |
| Default inbound message limit | 4 MiB | 4 MiB | 4 MiB |
| gRPC-Web | HTTP/2 only, opt-in | `tonic-web`, also HTTP/1.1 | No |

### Connections

| Feature | pbrs-grpc | Tonic | gRPC-Go |
| --- | --- | --- | --- |
| TLS and mutual TLS | rustls | rustls | Go TLS |
| Unix sockets | Yes | Yes | Yes |
| In-memory connections for tests | Yes | Custom connector | `bufconn` |
| HTTP proxy from the environment | Yes | Custom connector | Yes |
| Name resolution with refresh | DNS, static, custom | No resolver API | DNS, custom |
| Load balancing | Eight policies, custom | Balance over an endpoint list | Several policies, custom |
| xDS | [Opt-in, with gaps](xds.md#limits) | Separate alpha crate | Yes |

The built-in pbrs-grpc policies are pick first, round robin, weighted round
robin, ring hash, least request, random subsetting, priority and outlier
detection. You can also [write your own](../service-config.md#write-your-own-load-balancing-policy).

### Reliability

| Feature | pbrs-grpc | Tonic | gRPC-Go |
| --- | --- | --- | --- |
| Retry policies | [Yes, opt-in](../service-config.md) | No, use Tower | Yes, opt-in |
| Hedging | Unary calls, opt-in | No, use Tower | No |
| Wait for ready | Per call or per channel | Lazy connect only | Per call |
| Client health checking | Yes | No | Yes |
| Limit on active calls across the server | Yes, rejects the excess | Per connection, or Tower | Streams per connection |
| Graceful shutdown | Yes | Yes | Yes |

### Operations

| Feature | pbrs-grpc | Tonic | gRPC-Go |
| --- | --- | --- | --- |
| Health and reflection | Built in | `tonic-health`, `tonic-reflection` | Built in |
| Interceptors | Client, server, response | Client, server | Client, server |
| Tower middleware | Opt-in | Yes | No |
| Authorization policies | Yes | No | Yes |
| Channelz | Yes, mount it to expose it | No | Yes |
| Binary logging | Opt-in, [partial](../grfc.md#observability) | No | Yes |
| OpenTelemetry | Opt-in | Application middleware | Yes |

The [Tonic feature audit](../parity.md#tonic-feature-matrix) goes through the
Tonic API one surface at a time and links the tests. The
[gRFC matrix](../grfc.md) does the same for gRPC proposals.

<a id="omissions"></a>
<a id="5-resilience-retries--explicit-omissions"></a>

## What pbrs-grpc lacks

**Maturity.** `pbrs-grpc` is at version 0.x and is much younger than Tonic and
gRPC-Go. Its [long-running qualification](../release-readiness.md#release-checklist)
is not finished, and its [support policy](../support-policy.md) is a proposal.

**Protocols.**

- There is no HTTP/1.1 listener. HTTP/1.1 gRPC-Web needs the
  [Axum recipe](../../examples/axum-cohost/README.md) or a proxy.
- gRPC-Web covers unary and server-streaming calls. The other two shapes
  return `UNIMPLEMENTED`.
- HTTP/3 and ALTS are not supported.

**Retries.**

- Hedging does not work for streaming calls.
- Streaming calls can be retried only until the response starts.
- Uploads can be retried from a bounded buffer when you send through the
  generated sender. Requests from your own `Stream` are not replayed.

**Load balancing.**

- `Endpoint::balance_list`, `balance_channel` and `balance_keyed` accept plaintext
  endpoints only. Use `Channel::connect_tls_uri` for balancing over TLS.
- xDS is optional and has [some limits](xds.md#limits).

**Security.**

- No constructor skips certificate verification. This is deliberate.
- Built-in TLS works on x86-64 and AArch64. Other targets need
  [your own rustls configuration](../release-readiness.md#target-portability).
- Built-in TLS has no post-quantum key exchange.

**Server policing.** The server does not limit how often clients send
keepalive PINGs.

<a id="6-benchmark-fairness-sb-01"></a>

## Performance

In the [recorded comparison](../benchmarks/README.md) with Tonic 0.14.6, both
sides used the same Prost messages over plaintext loopback on a shared x86-64
host. A `pbrs-grpc` client and server together reached 1.05× to 1.62× the
throughput of a Tonic pair across nine workloads.

Changing only the server gave a smaller gain, and it lost two of the nine
workloads: 0.96× for ping-pong streams and 0.99× for four-message server
streams. [Every endpoint pair](../evidence/scheduling-20261219/readers/prost.csv)
is published.

Both sides ran with the same socket, window and frame settings. The
[parity audit](../parity.md#how-the-transport-comparison-is-matched) explains
how the harness checks that. Measure [your own workload](../benchmarks/running.md)
before you decide.

## Porting connection and call settings

The first column has gRPC-Go option names and Tonic builder methods. Each row
gives the closest `pbrs-grpc` API and the behavior to check.

| Peer setting | Native API | Behavior |
|---|---|---|
| `WithAuthority` | `Channel::origin` | Overrides HTTP/2 `:authority`. Configure the TLS verification name separately with `ClientTls`. |
| `WithConnectParams` | `ChannelConfig::connect_timeout` | Bound each dial. A failed static connection redials on demand. `Channel::wait_for_ready` can retry the handshake within the RPC deadline. |
| `WithContextDialer` | `Endpoint::connect_with_connector` | Uses one connection. `connect_with_redial` runs the connector again for every reconnect. `Channel::from_io` takes an open stream. |
| `WithNoProxy` | `Channel::connect` | TCP dials consult `HTTPS_PROXY` and `NO_PROXY`. Use an explicit connector when the application owns proxy selection. |
| `WithInsecure` | `Channel::connect` | The direct TCP constructor uses cleartext HTTP/2. Use `Channel::connect_tls` for authenticated TLS. |
| `WithIdleTimeout` | `ChannelConfig::max_connection_idle` | Idle time starts after the last outstanding RPC. Long-lived streams count as active. |
| `WithDefaultServiceConfig` | `Channel::service_config` | Attach a parsed service configuration. [Method selection and precedence](../service-config.md) also cover resolver updates. |
| `WithDisableHealthCheck` | `ChannelConfig::health_checking` | Pass `false` to disable client health gating. Otherwise `healthCheckConfig` turns it on for resolver-managed channels. |
| `WithMaxCallAttempts` | `ServiceConfig` | Policies allow at most five attempts, plus one [transparent retry](../retry-contract.md). |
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

<a id="7-feature-parity-with-tonic-tc-08"></a>

## Next steps

- [Migrate from Prost, Google's crate or Tonic](migration.md)
- [Make a Tonic service faster](tonic.md)
- [Read the full Tonic feature audit](../parity.md#tonic-feature-matrix)
- [See what works today](../status.md)
