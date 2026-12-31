# Transport controls

Native Linux TCP sockets can use the HTTP/2 PING acknowledgement timeout
to bound how long sent data can remain unacknowledged.
Configure them before connecting or starting a server.

The endpoint-origin APIs below are available in `pbrs-grpc` `0.1.0` (first
introduced in the older `0.1.0-alpha.3` preview).

## Client configuration

```rust
use std::time::Duration;
use pbrs_grpc::{Channel, ChannelConfig, Endpoint, Status};

async fn connect() -> Result<Channel, Status> {
    Endpoint::from_static("http://127.0.0.1:50051")?
        .with_config(
            ChannelConfig::default()
                .tcp_nodelay(true)
                .keep_alive_interval(Duration::from_secs(30))
                .keep_alive_timeout(Duration::from_secs(10))
                .keep_alive_while_idle(false),
        )
        .connect()
        .await
}
```

| Setting | Default | Effect |
|---|---|---|
| `tcp_nodelay` | `true` | Disables Nagle's algorithm on native TCP connections, including TLS. |
| `local_ip_address` | OS-selected source | Selects a source IPv4 or IPv6 address for native TCP dials with an OS-assigned port. |
| `happy_eyeballs_delay` | 250 ms | Sets the interval between successive connection attempts in the resolver's `pick_first` race. |
| `tcp_user_timeout` | Environment, HTTP/2 keepalive timeout when enabled, or kernel default | Limits how long Linux TCP can wait for acknowledgement of sent data or for the peer's zero receive window to reopen. |
| `keep_alive_interval` | Disabled | Sends HTTP/2 PINGs at the configured interval. |
| `keep_alive_timeout` | 20 seconds | Closes a connection whose PING is not acknowledged in time. |
| `keep_alive_while_idle` | `false` | Allows interval PINGs without an active RPC. |
| `max_connections_per_subchannel` | 1 | [Opens more connections](#open-more-connections-at-the-stream-limit) while calls wait for the server's stream limit. |

Idle PINGs are off by default, as in gRFC A8 and tonic. Releases up to 0.1.3
sent them. Servers often refuse them, so turn them on only for a server that
permits them. Setting this flag does not enable keepalive by itself. Without
it, an outstanding response stream still counts as active until it completes or is
dropped. A PING already sent keeps its original acknowledgement deadline even
if the RPC ends.

The idle policy also applies when `adaptive_window(true)` is enabled. Separate
BDP probes triggered by received DATA remain enabled. TCP operating-system
keepalive uses the separate `tcp_keepalive*` settings.

Use `ChannelConfig::tcp_user_timeout(duration)` on native Linux TCP channels,
including TLS and the TCP leg to an HTTP CONNECT proxy. The native connector
applies it after TCP connect or proxy CONNECT, before TLS and HTTP/2 setup.
An explicit setting takes precedence over `PBRS_TCP_USER_TIMEOUT_MS`.
Pass `Duration::ZERO` to use the kernel default even when the variable is set.
With neither override, enabling HTTP/2 keepalive on the channel or server
also sets the Linux socket timeout to the PING acknowledgement timeout
(20 seconds by default). In the client example above it is 10 seconds.
Setting only `keep_alive_timeout` leaves keepalive disabled and the kernel
default in effect. TCP keepalive probes are configured separately.
This behavior is in the checkout following the `0.1.1` release.
Other platforms, Unix sockets, `Channel::from_io` and caller connectors skip
this socket option.
[Upstream gRFC A18](https://github.com/grpc/proposal/blob/master/A18-tcp-user-timeout.md)

## When the server reports too many PINGs

Check the server’s minimum keepalive interval. If it disallows idle PINGs, set
`keep_alive_while_idle(false)`. Keepalive is off until you set an interval.

On `main`, a native channel that receives HTTP/2 GOAWAY with
`ENHANCE_YOUR_CALM` and the exact text `too_many_pings` doubles the interval
for new connections. For example, if two pooled connections both ping every
30 seconds and both receive that warning, the next connection waits 60 seconds.
A warning on the 60-second connection raises the interval to 120 seconds.

Clones share the adjustment. An independent channel starts with its own
setting. Existing timers, `Channel::config()` and the acknowledgement timeout
stay unchanged. The client emits a `tracing` warning when it raises the interval.

## Limit the PINGs that clients send

A server closes a connection whose client sends PINGs too often. The defaults
are those of other gRPC servers: one PING every five minutes during a call,
and one every two hours without a call. The third PING that comes early gets
GOAWAY with `ENHANCE_YOUR_CALM` and `too_many_pings`, and calls on that
connection fail. Response headers and messages in between start the count
again.

If your clients send keepalives more often, permit it before you upgrade:

```rust
use std::time::Duration;
use pbrs_grpc::ServerConfig;

let config = ServerConfig::new()
    .permit_keep_alive_time(Duration::from_secs(20))
    .permit_keep_alive_without_calls(true);
```

Choose a time a little below the clients' interval. `Duration::ZERO` permits
any rate. [Check against grpc-go](../../tests/interop/README.md#keepalive-limits)

## Open more connections at the stream limit

A server limits how many calls one connection carries at a time, often to
100. More calls than that wait. Let the channel open more connections instead:

```rust
use pbrs_grpc::ChannelConfig;

let config = ChannelConfig::new().max_connections_per_subchannel(4);
```

While calls wait, the channel dials one more connection to that backend at a
time, up to four. Calls prefer the oldest connection with room, and waiting
calls start in the order they came. An added connection closes after 30
seconds without a call, or after `max_connection_idle` if that is set.

This works for direct channels and for each backend of every load balancing
policy. Weights and load balancing counts stay per backend, however many
connections it has. For a direct channel the number includes
[`connections`](operations.md), which are always open.

The service that you call can choose the number instead, with
`"connectionScaling": {"maxConnectionsPerSubchannel": 4}` in its
[service config](../service-config.md#resolver-and-health-settings) or
`per_host_thresholds.max_connections` in an xDS cluster.
`max_connections_per_subchannel_limit` (10 by default) bounds what it can ask
for. [gRFC A105](https://github.com/grpc/proposal/blob/master/A105-max-concurrent-streams-connection-scaling.md) ·
[Tests](../../pbrs-grpc/tests/connection_scaling.rs)

## Can an open stream finish when another call retries?

Yes, if the peer keeps the original connection open. Suppose you’re watching
updates on stream 1 when a unary call starts on stream 3. The peer sends
GOAWAY with last stream ID 1, or refuses stream 3 with `REFUSED_STREAM`.
The client can retry the unary call on a new connection while your watch
continues on the old one. You don’t need to restart the watch.

This works on direct, resolver and balanced channels. The original RPC keeps
its deadline. With `max_connection_age` enabled, `max_connection_age_grace`
bounds the drain once the pool retires that connection. `Channel::from_io`
has no address to redial. A dropped connection alone gives no proof that
the peer skipped the request, so the [retry rules](../retry-contract.md)
still apply.

If you log headers, `ClientHeader` records the initial authority once.
[Find the responding peer](../service-config.md#which-server-answered-a-hedged-call)
on `ServerHeader`, or on `ServerTrailer` for a trailers-only reply.

## Select a client source IP

In the `pbrs-grpc 0.1.2` candidate, an eager or lazy native TCP endpoint can
select the source IP just as a Tonic 0.14.6 endpoint can. For example, a client
dialing an IPv4 loopback server can request the IPv4 loopback interface:

```rust
use std::net::{IpAddr, Ipv4Addr};
use pbrs_grpc::{Channel, Endpoint, Status};

async fn connect() -> Result<Channel, Status> {
    Endpoint::from_static("http://127.0.0.1:50051")?
        .local_address(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)))
        .connect()
        .await
}
```

The OS allocates the source port. Pass `None` to clear an inherited bind,
including a fixed port. For static or watched balancing, set
`ChannelConfig::local_ip_address` on the shared configuration. Use
`ChannelConfig::local_address(SocketAddr)` to select a port explicitly.
Choose a source IP in the dial target's address family. These options apply
when the native transport opens the TCP socket.
[Loopback tests](../../pbrs-grpc/tests/transport_policies.rs) ·
[Tonic Endpoint API](https://docs.rs/tonic/0.14.6/tonic/transport/struct.Endpoint.html#method.local_address)

## Race resolved addresses

For a resolver-managed `pick_first` channel, use
`ChannelConfig::new().happy_eyeballs_delay(Duration::from_millis(150))` to
start the next address after 150 ms while a previous attempt is still
handshaking. The first connection to finish its handshakes wins. If the
latest attempt fails, the next address can start immediately. Failure of an
older attempt leaves the latest attempt's timer running. The setting uses
whole milliseconds and clamps to 100 ms through 2 seconds. The getter is
`connection_attempt_delay()`. This option is in development after the
`0.1.2` candidate at `f1677ea`.
[gRFC A61](https://github.com/grpc/proposal/blob/master/A61-IPv4-IPv6-dualstack-backends.md) ·
[Resolver tests](../../pbrs-grpc/tests/resolver.rs)

## Request origin and dial target

`Endpoint::origin(uri)` sets the request URI's scheme and authority without
changing dialing, TLS or certificate server-name choices. It takes an
`http::Uri`, supports any valid scheme, and ignores the origin's path and
query so the RPC keeps its method path. An origin missing a scheme or
authority is rejected when an RPC starts, before hooks, encoding or headers.

`Channel::request_scheme()` reports that logical wire scheme.
`Channel::scheme()` and client interceptor security context keep their
transport scheme. A later `Channel::origin(authority)` replaces only the
authority on that clone and preserves the logical scheme. Static and watched
balance helpers validate origins as part of admitting an endpoint list.
Per-endpoint origins for balanced channels are available on `main` after the
`pbrs-grpc 0.1.1` release. That release supports origins on direct channels.

On `main` after the `f1677ea` candidate, `Endpoint::balance_list` and
`Endpoint::balance_channel` also accept plaintext DNS targets such as
`http://backend.example:8080`. New connections dial the hostname, including
after a disconnect. The selected URI supplies the request authority and the
shared channel configuration supplies socket settings. A full-URI route
retains its identity across an origin-only update. For TLS with a named peer
use a TLS channel with a resolver-managed target.
[Balanced endpoint tests](../../pbrs-grpc/tests/balance_executors.rs)

The [endpoint-origin tests](../../pbrs-grpc/tests/endpoint_origin.rs) cover all
four call shapes, eager/lazy/custom connections, TLS/SNI, clone overrides and
Tonic comparisons.

## Server TCP behavior

`ServerConfig::tcp_nodelay(bool)`, `Server::tcp_nodelay(bool)` and
`Router::tcp_nodelay(bool)` control accepted TCP sockets. Generated native server
wrappers forward the same setting. TLS uses the configured socket option too.
Unix sockets and caller-supplied I/O do not receive native TCP tuning.

`keep_alive_interval` and `keep_alive_timeout` control the PINGs that a server
sends. `keep_alive_while_idle` is a client setting.

## Connection executors

Use `Endpoint::executor(handle)` to run connection drivers on a chosen Tokio
runtime handle. The selection persists through eager and lazy connections,
reconnections and custom connectors. Connected I/O can use
`Channel::from_io_with_executor`.

Servers, routers and generated native server wrappers also expose
`executor(...)`. Server handlers run inside their connection driver. A custom
scheduler implements the public `Executor` trait and receives an
`ExecutorFuture` to poll or drop. The executor and its Tokio runtime must remain
usable for the whole connection lifetime, including responses that outlive the
last channel handle. A custom executor also overrides connection placement
when using per-core serving; accept loops keep their existing placement.

This selects connection scheduling. Socket I/O, timers and retry, upload,
resolver and keepalive helper tasks still require Tokio. `serve_connection`
remains polled by its caller; an executor setter does not move that
caller-owned future.

`Endpoint::balance_list` and `balance_channel` retain each endpoint's executor.
Their plaintext IP endpoint lists use the full URI as the connection key:
different URIs can dial the same socket with different executors. The last
entry for an identical URI wins. The helpers' `config` argument supplies the
shared connection settings.

The watched helper processes full snapshots directly. Unchanged endpoint
clones retain their connections. An origin-only update also retains the
connection. A changed executor for the same URI replaces its connection lazily.
Existing RPCs drain within `max_connection_age_grace`.
An empty update removes every peer. An invalid update leaves the previous
valid list active and emits a channelz warning. This differs from tonic's
keyed `Change` API: tonic may use a previous ready entry once while its
replacement becomes ready; native snapshots stop selecting that entry when
the update is processed.

Balanced RPCs use the selected endpoint's logical origin when configured.
The endpoint URI supplies the authority and the transport supplies the scheme
when the origin is unset. Each retry or hedge uses the routing of the selected
connection. `Channel::origin` pins authority for requests from that clone,
including when the supplied value equals its existing configured authority.
The selected endpoint's logical scheme still applies. Health Watches use the
selected dial URI's authority and transport scheme.

`Channel::authority()`, generated client getters, `Outgoing::authority()` and
client `CallLabels::authority()` expose the configured channel context before
a peer is selected. They can differ from a balanced RPC's wire authority.
Server `Request::authority()` and client binary-log headers expose the selected
wire authority. `Channel::request_scheme()` reports the configured scheme
before selection, which is the transport scheme on a balanced channel.

Connection settings remain shared. These helpers still support only plaintext
IP endpoints. Use resolver channels for the existing DNS, Unix and TLS
routing APIs.

See the [executor tests](../../pbrs-grpc/tests/custom_executor.rs),
[balanced executor tests](../../pbrs-grpc/tests/balance_executors.rs), and
[transport policy tests](../../pbrs-grpc/tests/transport_policies.rs) for working
examples and lifecycle checks. The [comparison guide](comparison.md) lists the
remaining tonic migration differences.
