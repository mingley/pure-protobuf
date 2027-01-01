# Tonic and Prost parity audit

This page records how `pbrs` and `pbrs-grpc` line up with Tonic 0.14.6 and
Prost 0.14.4, feature by feature, with the tests behind each claim. If you are
choosing a crate, start with the shorter [comparison](guides/comparison.md).

## On this page

- [Summary](#what-is-verified)
- [Tonic feature matrix](#tonic-feature-matrix)
- [Tonic example ports](#tonic-example-ports)
- [Prost behavior](#compatibility)
- [How the transport comparison is matched](#how-the-transport-comparison-is-matched)
- [Performance studies](#performance)
- [Rerun the audit](#reproduce-and-check-claims)

<a id="what-is-verified"></a>

## Summary

| Question | Answer |
| --- | --- |
| Does pbrs follow the Protobuf specification? | Native bindings pass all 6,540 cases of Google's v35.1 suite. [Results](status.md#protobuf-compatibility) |
| Can Tonic and Prost users adopt it in steps? | Yes. You can change messages or transport first. [Routes](guides/comparison.md#choose-a-migration-path) |
| Does pbrs-grpc cover Tonic's features? | Mostly. The [matrix](#tonic-feature-matrix) lists each difference. |
| Does it work with other gRPC implementations? | The gRPC-Go, C++ and Tonic peer suites pass, except for listed unsupported cases. [Results](status.md#grpc-interoperability) |
| Is it always faster? | No. It wins many workloads and loses some. [Benchmarks](benchmarks/README.md) |
| Is the HTTP/2 layer fully qualified? | No. See below. |

**HTTP/2 qualification is still open.** Eight local client probes cover
resets, GOAWAY, PING, concurrent streams and DATA padding, and they pass. The
original upstream runner has not been run for those client cases. Against the
native server, the original Go probes passed five of six framing cases and
none of the three TLS cases. The [interop registry](../tests/interop/README.md)
explains the runner's limits and the independent checks. The references are
[RFC 9113](https://www.rfc-editor.org/rfc/rfc9113.html) and the
[gRPC wire protocol](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md).

## Tonic feature matrix

- **Same** means an equivalent feature with a test.
- **Differs** means the feature exists, but the API or the behavior is not the
  same. Migration may need code changes.

<a id="server-builder-routing-and-serving"></a>

### Server

| Tonic | pbrs-grpc | Status |
| --- | --- | --- |
| `add_service`, `add_optional_service` | The same names on `Server` and `Router` | Same |
| `serve`, `serve_with_shutdown`, `serve_with_incoming` | The same names, and `serve_until_shutdown` | Same |
| Custom listener, Unix socket, in-process | `Incoming`, `serve_unix*`, `serve_connection` | Same |
| `tls_config` | `serve_tls*` with a `ServerTls` | Differs |
| `tcp_nodelay`, `tcp_keepalive*` | `ServerConfig` setters | Same |
| `http2_keepalive_interval`, `_timeout` | `keep_alive_interval`, `keep_alive_timeout` | Same |
| Window, frame, header and reset limits | `ServerConfig` setters | Same |
| `http2_adaptive_window` | `adaptive_window(true)` | Differs |
| `max_connection_age`, `_grace` | The same names, with jitter on the age | Same |
| `concurrency_limit_per_connection` | `max_concurrent_streams` | Differs |
| `load_shed` | `max_concurrent_rpcs` | Differs |
| `timeout` | `ServerConfig::timeout`, also for one service | Differs |
| `layer` | `Router::layer`, or `ServiceExt::layer` for one service | Differs |
| `trace_fn` | The same name on `Router`, `Server` or one service | Same |
| `accept_http1` | Tower and Hyper recipe | Differs |

What differs:

- **TLS** is an argument of the serving method, not a builder setting. ALPN
  `h2` is required. Configurations passed to `from_rustls` keep their own
  verification and session rules.
- **Adaptive windows** are off by default and grow to a cap you set. In
  [local measurements](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/tc-15-adaptive-window.md)
  they beat small fixed windows and lost to the larger fixed ones on loopback.
- **`max_concurrent_rpcs`** counts calls across the whole server and rejects
  the excess with `RESOURCE_EXHAUSTED`. Tonic counts per connection.
- **`timeout`** is a gRPC deadline. The earlier of it and the client's deadline
  applies. Tonic drops the service future.
- **Layers** see `pbrs_grpc::RequestBody` in place of Tonic's body type. Each
  layered call takes an extra in-memory HTTP/2 stream.
- **Service settings.** Message limits, timeout, RPC cap, send buffer and
  compression can differ per service. Other settings belong to connections.
  Serving fails if a mounted service has a different value for one.
- **HTTP/1.1** works for gRPC-Web when you put `tonic_web::GrpcWebLayer`
  around the router. See the [decision](decisions/http1-grpc-web.md) and the
  [Axum example](../examples/axum-cohost/README.md).

Tests: [lifecycle](../pbrs-grpc/tests/lifecycle.rs) ·
[incoming](../pbrs-grpc/tests/serving/incoming.rs) ·
[sockets](../pbrs-grpc/tests/serving/sockets.rs) ·
[TLS](../pbrs-grpc/tests/tls.rs) ·
[transport policies](../pbrs-grpc/tests/transport_policies.rs) ·
[resource bounds](../pbrs-grpc/tests/resource_bounds.rs) ·
[hostile peers](../pbrs-grpc/tests/hostile.rs) ·
[adaptive windows](../pbrs-grpc/tests/adaptive_window.rs) ·
[Tower server](../pbrs-grpc/tests/tower_server.rs) ·
[Tower layers](../pbrs-grpc/tests/tower_layers.rs) ·
[service settings](../pbrs-grpc/tests/serving/mounted_settings.rs) ·
[telemetry](../pbrs-grpc/tests/telemetry.rs) ·
[generated stubs](../pbrs-grpc/tests/codegen.rs)

<a id="endpoint-channel-dialing-and-client-overlays"></a>

### Client

| Tonic | pbrs-grpc | Status |
| --- | --- | --- |
| `connect`, `connect_lazy` | The same names, and `connect_pool` | Same |
| `Endpoint::from_shared` | The same name | Same |
| `connect_timeout` | The same name, covers TCP, TLS and HTTP/2 setup | Same |
| `timeout` | `ChannelConfig::timeout` | Differs |
| `concurrency_limit` | `ChannelConfig::max_concurrent_rpcs` | Differs |
| `rate_limit`, `buffer_size` | Tower layers on `Channel::tower_*` | Differs |
| `tcp_nodelay`, `tcp_keepalive*`, `local_address` | The same names | Same |
| `http2_keep_alive_interval`, `keep_alive_timeout` | `keep_alive_interval`, `keep_alive_timeout` | Same |
| `keep_alive_while_idle` | The same name, off by default | Same |
| Window, frame and header limits | `ChannelConfig` setters | Same |
| `http2_adaptive_window` | `adaptive_window(true)` | Differs |
| `user_agent`, `origin` | The same names | Same |
| `tls_config` | The same name on `Endpoint`, or `connect_tls*`, with a `ClientTls` | Differs |
| `connect_with_connector`, `connect_with_connector_lazy` | `connect_with_redial`, `connect_with_connector_lazy` | Differs |
| `balance_list`, `balance_channel` | On `Endpoint` | Differs |
| `executor` | `Endpoint::executor` | Differs |

What differs:

- **`timeout`** is a gRPC deadline that the server also sees. Expiry gives
  `DEADLINE_EXCEEDED`. Tonic gives `CANCELLED`.
- **`max_concurrent_rpcs`** rejects extra calls. Tonic queues them.
- **Tower layers** apply to one method at a time. For server-streaming and
  bidirectional calls, the service future ends at the response headers. Use
  deadlines and limits of the channel to cover the full stream.
- **TLS** has no `assume_http2`. The peer must negotiate `h2`. A custom
  verifier goes through `ClientTls::from_rustls`.
- **Custom connectors** are closures that return Tokio I/O. `connect_with_redial`
  calls yours again after a disconnect. `connect_with_connector` uses one
  connection.
- **Balancing** uses `balance_keyed` for keyed changes, where Tonic uses
  `balance_channel`. Each endpoint has its own TLS settings and executor.
  Other connection settings are shared, and an endpoint with different ones is
  rejected.
- **Executors** run connection tasks and handlers. Tokio still runs I/O,
  timers and helper tasks. See [connection executors](guides/transport-controls.md#connection-executors).

Tests: [connect](../pbrs-grpc/tests/serving/connect.rs) ·
[resolver](../pbrs-grpc/tests/resolver.rs) ·
[origins](../pbrs-grpc/tests/endpoint_origin.rs) ·
[user agents](../pbrs-grpc/tests/serving/user_agent.rs) ·
[limits](../pbrs-grpc/tests/serving/limits.rs) ·
[Tower client](../pbrs-grpc/tests/tower_client.rs) ·
[keepalive](../pbrs-grpc/src/keepalive.rs) ·
[policy retries](../pbrs-grpc/tests/policy_retry.rs) ·
[custom executors](../pbrs-grpc/tests/custom_executor.rs) ·
[balanced executors](../pbrs-grpc/tests/balance_executors.rs) ·
[balanced TLS](../pbrs-grpc/tests/balanced_tls.rs)

<a id="envelopes-metadata-status-streaming-compression-and-codecs"></a>

### Messages, metadata and status

| Tonic | pbrs-grpc | Status |
| --- | --- | --- |
| `Request`, `Response`, extensions | The same names | Same |
| `remote_addr`, peer certificates, connect info | The same facts, with Tonic-shaped connect info types | Same |
| `MetadataMap` | `Metadata` | Differs |
| `set_timeout` | The same name, and `set_wait_for_ready` | Same |
| `Status`, `Code`, details, source | The same names | Same |
| `Streaming` | The same name, also a `Stream` | Same |
| Interceptors | `Interceptor`, `ClientInterceptor`, `ResponseInterceptor` | Differs |
| gzip, deflate, zstd | gzip and deflate built in, zstd with a feature | Same |
| `send_compressed`, `accept_compressed`, size limits | Server, channel and per-call settings | Same |
| `Codec`, `Encoder`, `Decoder` | `CodecMessage` on the message type | Differs |

What differs:

- **Metadata** keys are strings. Reads do not check the `-bin` suffix, where
  Tonic has separate types for text and binary keys.
- **Interceptors** receive `Rpc` on a server and `Outgoing` on a client, not
  `Request<()>`.
- **Codecs** belong to the message type, not to the generated service.

Status codes for size limits and timeouts are different too. See
[behavior that differs](guides/migration.md#behavior-differences-from-tonic-014).

Tests: [RPC](../pbrs-grpc/tests/rpc.rs) ·
[client metadata](../pbrs-grpc/tests/serving/client_metadata.rs) ·
[connect info](../pbrs-grpc/tests/connect_info.rs) ·
[deadlines](../pbrs-grpc/tests/serving/deadlines.rs) ·
[middleware](../pbrs-grpc/tests/serving/middleware.rs) ·
[compression](../pbrs-grpc/tests/compression.rs) ·
[message size](../pbrs-grpc/tests/message_size.rs) ·
[codecs](../pbrs-grpc/tests/codec_generic.rs) ·
[Prost codec](../pbrs-grpc/tests/prost_codec.rs) ·
[Tonic adapter](../protobuf-tonic/tests)

<a id="ecosystem-services-protocols-tls-uds-and-shutdown"></a>

### Companion crates and platforms

| Tonic | pbrs-grpc | Status |
| --- | --- | --- |
| `tonic-health` | `pbrs_grpc::health` | Same |
| `tonic-reflection`, v1 and v1alpha | `pbrs_grpc::reflection` | Same |
| `tonic-types` | `ErrorDetails`, `Status::from_error_details` | Same |
| `tonic-web` | `grpc-web` feature | Differs |
| Roots, client identity, mutual TLS | `ClientTls`, `ServerTls` | Differs |
| Unix sockets, peer credentials | `connect_unix*`, `serve_unix*`, `PeerCred` | Same |
| Graceful shutdown | Every serving method has a shutdown variant | Same |

The `grpc-web` feature serves unary and server-streaming methods over HTTP/2,
in binary or text form, with an explicit CORS policy. HTTP/1.1 needs the
[Axum recipe](../examples/axum-cohost/README.md). TLS has no constructor that
skips verification. Neither framework implements the Connect protocol.

Tests: [health](../pbrs-grpc/tests/health.rs) ·
[client health checks](../pbrs-grpc/tests/lb_health.rs) ·
[reflection](../pbrs-grpc/tests/reflection.rs) ·
[gRPC-Web](../pbrs-grpc/tests/grpc_web.rs) ·
[HTTP/1.1 gRPC-Web](../examples/axum-cohost/tests/grpc_web_http1.rs) ·
[your own rustls configuration](../pbrs-grpc/tests/caller_rustls.rs)

<a id="example-migration-proof-tc-07"></a>
<a id="tonic-public-example-ports"></a>

## Tonic example ports

[`examples/tonic-ports`](../examples/tonic-ports/README.md) has a port of each
public Tonic example below. Each one runs its server and client in one process
as a test. The first group runs twice: once with Tonic-shaped stubs and pbrs
messages, and once with Prost messages.

| Example, both routes | Difference from the original |
| --- | --- |
| Hello world | None |
| Route guide, streaming | Short, fixed inputs instead of endless loops |
| Interceptor | Native interceptor types |
| Health | Checks one status, without the background loop |
| Reflection | Uses the crate's own client instead of `grpcurl` |
| TLS | Test certificates from this repository |
| Unix sockets | Unix only |
| Compression | Also covers zstd with the `zstd` feature |
| Rich errors | None |

| Example, native route | Difference from the original |
| --- | --- |
| Load balance | DNS resolver with `round_robin` instead of `balance_list` |
| Dynamic load balance | Rebuilds channels after a DNS change |
| JSON codec | `CodecMessage` on the message type |
| Tracing | An observer counts calls. `trace_fn` opens spans. |
| Authentication | Native interceptor types |
| Cancellation | `Request::cancelled` instead of a Tokio token |
| h2c | Prior knowledge only, no HTTP/1.1 upgrade |
| Tower | Client layers. The [Axum example](../examples/axum-cohost/README.md) shows server layers. |

[Cross-stack tests](../tests/interop/tonic/) connect original Tonic clients to
pbrs servers and the reverse. They cover hello world, all four route guide
shapes, streaming, compression and rich errors.

A stock Tonic server rejects compressed requests with `UNIMPLEMENTED` unless
the service calls `accept_compressed`. A pbrs client that uses
`send_compressed` reports that error, as gRPC-Go does.

For typed error details, a [comparison with grpcio](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-rich-status-20261207/README.md)
records absent, empty and malformed details.

<a id="compatibility"></a>

## Prost behavior

pbrs and Prost 0.14.4 agree on 652 of 654 proto3 parse and merge operations.
The other two come from one input with a wrong wire type. pbrs keeps that
field as unknown, and Prost rejects it. pbrs also rejects a proto2 message
with a missing required field, which Prost accepts. pbrs follows the Protobuf
conformance suite in both cases and does not copy Prost.

These generated-code tests compare against pinned Prost:

| Area | What the tests cover |
| --- | --- |
| [Generated consumers](../tests/proof/codegen_parity/README.md) | Round trips, naming, type URLs, `Any`, enums and attributes |
| [Comments](../tests/proof/comment_selectors/README.md) | Selectors for imported, nested, field and enum comments |
| [View accessors](../tests/proof/field_views/README.md) | 25 schemas in four storage profiles |
| [Service names](../tests/proof/rpc_names/README.md) | 55 names in all four stub modes |
| [Message and enum names](../tests/proof/namespace_symbols/README.md) | 34 names that shadow Rust or crate names |
| [Ordered maps](../tests/proof/ordered_maps/README.md) | 24 consumer groups and 18 selectors |
| [Selected bytes fields](../tests/proof/codegen_parity/bytes.md) | Selectors, values, shared and borrowed input |
| [Safe defaults](../tests/proof/safe_defaults/README.md) | Bindings that compile under `forbid(unsafe_code)` |
| [Nested map JSON](../tests/json_nested_descriptors.rs) | Recursive and imported maps |
| [Closed-enum maps](../tests/dynamic.rs) | Unknown values stay with their entry |
| [Alloc-only builds](../tests/proof/alloc_runtime/README.md) | Five profiles for `thumbv7em-none-eabi`, not run on hardware |

Against Tonic 0.14.6, all 18 raw comparisons of missing and empty messages
agree.

A few behaviors to know when you port code:

- Removing a map key deletes it completely. In maps with 16 or more entries,
  removal changes the order of the rest. The
  [earlier record](evidence/map-removal-20261106/README.md) measures the
  previous storage.
- `safe_message_defaults(true)` affects generated code only. The runtime still
  contains `unsafe` code.
- Regenerating only child messages does not change how an old parent stores
  them. See the [bytes](guides/bytes.md) and [maps](guides/maps.md) guides.

The [code generation guide](guides/codegen.md) covers the options.

## How the transport comparison is matched

`rpc-bench` gives both frameworks the same settings: TCP_NODELAY on, 8 MiB
stream windows, 16 MiB connection windows, 1,088 KiB frames, 256 streams, fixed
windows and a 16 KiB header list. These are the `pbrs-grpc` defaults, and the
Tonic peer is configured to match them.

Tonic ignores `tcp_nodelay` under `serve_with_incoming`. The harness sets it on
each accepted socket and reads it back. Every run stores the settings it
observed, and the harness prints no comparison when they differ. Older tables
in [benchmarks.md](benchmarks.md) from before this check are superseded.

<a id="performance"></a>

## Performance studies

Current results are on the [benchmarks page](benchmarks/README.md), with wins
and losses. The studies below are older. Each one describes the source revision
it names. All ran on shared x86-64 machines, and none supports a general
ranking. The [benchmark contract](benchmark-contract.md) says what such a claim
would need.

### Messages against Prost

- [December 14 matrix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/readme-20261214/README.md):
  pbrs won 70 of 140 comparisons in all three runs. Prost won 60, and 10
  varied.
- [Reflection](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/reflection-person-20261207/README.md):
  a dynamic parse, edit and encode took 397 ns against 770 ns for
  `prost-reflect`. Parse and read took 317 ns against 303 ns.
- [Nested reads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/nested-read-20261203/README.md):
  reading only the root of a depth-eight message took 107 ns against 178 ns.
  Reading every level took 482 ns with default storage, 164 ns with owned
  fields and 173 ns with Prost.
- [Decoding and maps](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/decode-and-map-speed-20261027/README.md):
  the default storage read a depth-64 message at 2.3 times the CPU of Prost.
  All 16 encoding cases favored pbrs. Small and duplicate-heavy maps lost to
  the standard `HashMap`.
- [Storage profiles](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/performance-fixes-20261027/README.md):
  owned fields read a deep tree about 20 times faster than the default storage
  of that revision, and encoded it more slowly. Reading a whole mixed message
  lost to Prost with both.
- [Runtime and generator](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/runtime-and-codegen-20261029/README.md) and
  [build cost](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb09-codegen-matrix.md):
  pbrs generates much more code than Prost, and small release builds of the
  generator were slower.
- [Why lazy storage was slow to read](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/parity-proof-20261027/README.md):
  each level validated the levels below it again.

To pick a storage profile, see
[owned nested fields](guides/codegen.md#choose-how-nested-messages-are-stored).

### Transport against Tonic

- [December 16 matrix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-endpoints-20261216/README.md):
  every endpoint pair, with gains and losses.
- [Server alone](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-matched-endpoints-20261203/README.md):
  the native server reached 1.50 times Tonic's unary throughput, and 0.80
  times on four-message server streams with 1.88 times the p99 latency.
- [Stream shapes](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-stream-shapes-20261203/README.md):
  0.90 times Tonic at four replies and 0.74 times at sixteen, with fewer than
  half the allocations.
- [First reply](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-first-reply-20261207/README.md):
  at 500 calls per second, the p99 of the first reply was 2.71 ms against
  2.53 ms.
- [Paced replies](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-paced-replies-20261207/README.md):
  with 10 ms pauses, p50 and p99 were 34.73 and 36.81 ms against 34.15 and
  83.83 ms.
- [DATA boundary](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-data-chain-boundary-20261207/README.md)
  and its [same-payload trial](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-data-chain-boundary-20261207/same-payload/README.md):
  copying the last frame cut socket writes but raised p99 in two of four
  blocks. The change was not adopted.

<a id="reproduce-and-check-claims"></a>

## Rerun the audit

The [test index](../tests/proof/README.md) lists the pinned consumers and
commands. The default Protobuf comparison with Prost fails on purpose, because
the two differences above exist. Its known-differences mode passes only when
exactly those differences occur. The
[parity workflow](../.github/workflows/parity.yml) runs that mode, so a green
run means that the audit was reproduced, including the gaps.

The [RPC ranking check](../tests/proof/ranking/README.md) recomputes intervals
from raw samples and rejects missing peers, changed settings and incomplete
calls. It cannot prove that a host was quiet.

## Next steps

- [Migrate your code](guides/migration.md)
- [See what works today](status.md)
- [Check gRPC proposals](grfc.md)
- [Read the benchmarks](benchmarks/README.md)
