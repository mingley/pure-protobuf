# Tune connections

Most services run well on the defaults. Use this page when connections drop,
when one connection is not enough, or when you must control how a client dials
its server.

Set transport options before you connect or start serving. Changing them later
does not affect connections that already exist.

**On this page**

- [Keep connections alive](#keep-connections-alive)
- [Fix a "too many pings" error](#fix-a-too-many-pings-error)
- [Detect a dead peer sooner on Linux](#detect-a-dead-peer-sooner-on-linux)
- [Use more connections or cores](#use-more-connections-or-cores)
- [Replace connections without breaking streams](#replace-connections-without-breaking-streams)
- [Choose the source IP](#choose-the-source-ip)
- [Try several addresses at once](#try-several-addresses-at-once)
- [Send a different authority](#send-a-different-authority)
- [Balance across a list of endpoints](#balance-across-a-list-of-endpoints)
- [Run connections on another runtime](#run-connections-on-another-runtime)

<a id="client-configuration"></a>
<a id="keepalive"></a>

## Keep connections alive

Firewalls and NAT gateways can drop idle connections without telling either
side. HTTP/2 PINGs keep a connection in use and detect a peer that is gone.
They are off by default.

```rust
use pbrs_grpc::{Channel, ChannelConfig, Endpoint, Status};
use std::time::Duration;

async fn connect() -> Result<Channel, Status> {
    Endpoint::from_static("http://127.0.0.1:50051")?
        .with_config(
            ChannelConfig::new()
                .keep_alive_interval(Duration::from_secs(30))
                .keep_alive_timeout(Duration::from_secs(10))
                .keep_alive_while_idle(false),
        )
        .connect()
        .await
}
```

| Setting | Default | Effect |
| --- | --- | --- |
| `keep_alive_interval` | Off | Sends a PING at this interval |
| `keep_alive_timeout` | 20 s | Closes the connection if a PING is not acknowledged in time |
| `keep_alive_while_idle` | `false` | Sends PINGs even with no active call. Client only. |

Releases up to 0.1.3 sent PINGs on idle connections. Many servers refuse
them, so turn them on only for a server that permits them. An open response
stream counts as an active call until it ends or you drop it.

When a PING fails, the connection closes and a later call can dial again.
Calls that were running follow the [retry rules](../retry-contract.md).

A server has the same `keep_alive_interval` and `keep_alive_timeout` on
`ServerConfig`.

### Use TCP keepalive instead

TCP keepalive is separate and also off by default. Turn it on with
`tcp_keepalive(idle_time)` on either configuration. Then adjust the probes with
`tcp_keepalive_interval` and `tcp_keepalive_retries`. Those two do nothing on
their own.

`tcp_nodelay` is on by default, which avoids delays on small messages.

<a id="when-the-server-reports-too-many-pings"></a>

## Fix a "too many pings" error

Some servers limit how often a client may ping. They close the connection with
the message `too_many_pings`.

Raise `keep_alive_interval` to at least the server's minimum. If the server
does not allow pings on idle connections, leave `keep_alive_while_idle` off.

The client also backs off by itself. After such a warning, new connections use
twice the interval of the one that was closed, and the client logs a `tracing`
warning. Clones of a channel share the new interval. Separate channels do not.

<a id="tcp-user-timeout"></a>

## Limit the PINGs that clients send

A server closes a connection whose client sends PINGs too often. The defaults
are those of other gRPC servers: one PING every five minutes during a call,
and one every two hours without a call. The third PING that comes early gets
GOAWAY with `ENHANCE_YOUR_CALM` and `too_many_pings`, and calls on that
connection fail. Response headers and messages in between start the count
again. PINGs that clients send to measure bandwidth, as grpc-go does when a
message arrives, do not count: each DATA frame from the server allows one.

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

## Detect a dead peer sooner on Linux

The TCP user timeout limits how long sent data can wait for an
acknowledgement. It applies to TCP connections on Linux, including TLS.

The first of these that is set wins:

1. `ChannelConfig::tcp_user_timeout`. A zero duration means the kernel default.
2. The `PBRS_TCP_USER_TIMEOUT_MS` environment variable, when it is above zero.
3. `keep_alive_timeout`, but only when keepalive is on.
4. The kernel default.

Servers follow steps 2 to 4. Other platforms, Unix sockets, `Channel::from_io`
and custom connectors skip this option. The behavior follows
[gRFC A18](https://github.com/grpc/proposal/blob/master/A18-tcp-user-timeout.md).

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

## Use more connections or cores

**On the client**, all calls share one HTTP/2 connection by default.
`ChannelConfig::connections(n)` opens several to the same address and spreads
calls across them. Try it when one connection keeps a core busy, or when the
server's limit on streams holds calls back.

**On the server**, `serve_per_core(addr, cores, shutdown)` runs one listener
and one single-threaded runtime per core. `serve_tls_per_core` does the same
with TLS. All cores share the connection and call limits. This works for TCP
only.

Both change how load is spread, so measure with your own traffic before you
adopt them.

Flow-control windows are 16 MiB for each connection and 8 MiB for each stream.
Lower them to save memory. See
[resource budgets](../resource-budgets.md#5-http2-flow-control-and-framing).

<a id="can-an-open-stream-finish-when-another-call-retries"></a>

## Replace connections without breaking streams

A server can ask a client to move to a new connection, for example during a
deployment. New calls then use a new connection. Streams that the server
already accepted continue on the old one, if the server keeps it open.

For example, you watch updates on one stream and start a unary call. The server
sends GOAWAY and refuses only the new call. The client can retry that call on a
new connection while your watch keeps running.

- The original stream keeps its deadline.
- With `max_connection_age` set on the channel, `max_connection_age_grace`
  limits how long old streams can take to finish.
- `Channel::from_io` has no address, so it cannot reconnect.
- A connection that simply drops does not prove that the server skipped the
  call. The [retry rules](../retry-contract.md) still apply.

To find out which server answered in a binary log, read
[how a retry looks in the log](../service-config.md#what-does-a-retry-look-like-in-the-log).

<a id="select-a-client-source-ip"></a>

## Choose the source IP

On a host with several addresses, pick the one to dial from:

```rust
use pbrs_grpc::{Channel, Endpoint, Status};
use std::net::{IpAddr, Ipv4Addr};

async fn connect() -> Result<Channel, Status> {
    Endpoint::from_static("http://127.0.0.1:50051")?
        .local_address(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)))
        .connect()
        .await
}
```

The operating system picks the port. The source and the target must both be
IPv4 or both be IPv6. Pass `None` to clear an earlier choice.

To fix the port too, use `ChannelConfig::local_address`. For a balanced
channel, set `ChannelConfig::local_ip_address` on the shared configuration.
These options apply only when the library opens the TCP socket itself.

<a id="race-resolved-addresses"></a>

## Try several addresses at once

When a name resolves to several addresses, a `pick_first` channel does not wait
for the first one to time out. It starts the next attempt after 250 ms and
keeps the first connection that completes its handshakes. If the latest attempt
fails, the next one starts at once.

Change the delay with `ChannelConfig::happy_eyeballs_delay`. It accepts 100 ms
to 2 seconds and moves other values into that range. The behavior follows
[gRFC A61](https://github.com/grpc/proposal/blob/master/A61-IPv4-IPv6-dualstack-backends.md).

<a id="request-origin-and-dial-target"></a>

## Send a different authority

A proxy or virtual host may need a different name than the address you dial.
`Endpoint::origin(uri)` sets the scheme and authority that calls carry. It does
not change the dialed address, TLS or the certificate name.

The URI needs both a scheme and an authority. Without them, calls fail before
anything is sent. Its path and query are ignored.

To change only the authority on an existing channel, use
`Channel::origin(authority)`. It applies to that clone.

`Channel::request_scheme()` reports the scheme that calls carry, and
`Channel::scheme()` reports the transport's own. The
[origin tests](../../pbrs-grpc/tests/endpoint_origin.rs) show each combination.

## Balance across a list of endpoints

`Endpoint::balance_list` spreads calls over a fixed list, in turn.
`Endpoint::balance_channel` does the same for a list that changes while the
channel is in use.

```rust
use pbrs_grpc::{Channel, ChannelConfig, Endpoint, Status};

async fn connect() -> Result<Channel, Status> {
    let endpoints = vec![
        Endpoint::from_static("http://10.0.0.1:50051")?,
        Endpoint::from_static("http://backend.example:50051")?,
    ];
    Endpoint::balance_list(endpoints, ChannelConfig::new()).await
}
```

An `https` endpoint uses TLS and a `unix:///path` endpoint a Unix socket. By
default, a certificate must match the host in the URI and lead to a public
root. Set `tls_config` for a private CA or another name:

```rust
use pbrs_grpc::{Channel, ChannelConfig, ClientTls, Endpoint, Status};

async fn connect_private(ca: &[u8]) -> Result<Channel, Status> {
    let tls = ClientTls::ca("orders.internal", ca)?;
    let endpoints = vec![
        Endpoint::from_static("https://10.0.0.1:50051")?.tls_config(tls.clone())?,
        Endpoint::from_static("https://10.0.0.2:50051")?.tls_config(tls)?,
    ];
    Endpoint::balance_list(endpoints, ChannelConfig::new()).await
}
```

For other policies or DNS refresh, use `Channel::connect_uri` or
`Channel::connect_tls_uri` with a [resolver target](../resolver-contract.md).

- **Settings.** All endpoints share the configuration you pass. Each keeps its
  own TLS settings, origin and executor. An endpoint with other connection
  settings is rejected.
- **Security.** If the first list has only TLS endpoints, later lists must too.
  In a mixed list, credentials that need TLS fail on plaintext endpoints.
- **Identity.** The full URI identifies an endpoint. Two URIs can point to the
  same socket. For duplicates, the last one wins.
- **Updates.** Each update replaces the whole list. Unchanged endpoints keep
  their connections. Reuse clones of one `ClientTls`, because a new one
  reconnects. Calls on a removed endpoint get
  `max_connection_age_grace` to finish.
- **Bad updates.** An empty list removes every endpoint. An invalid list is
  ignored, the last valid one stays in use, and channelz records a warning.

Each call carries the authority of the endpoint that was picked. Setting
`Channel::origin` fixes it for that clone instead. `Channel::authority()` and
client interceptors run before the pick, so they can report a different value.

Tonic's version takes keyed changes, not whole lists. See the
[comparison](comparison.md) if you are moving from it, and the
[balancing tests](../../pbrs-grpc/tests/balance_executors.rs) for each case.

<a id="connection-executors"></a>

## Run connections on another runtime

By default, connections run on the runtime that created them.
`Endpoint::executor(handle)` moves them to another Tokio runtime, for example
to keep network work away from slow application tasks. It also covers
reconnects. For I/O that is already connected, use
`Channel::from_io_with_executor`.

`Server`, `Router` and generated servers have `executor` too. Handlers run
inside their connection's task, so they move with it.

- The runtime must stay alive as long as any connection, including while a
  response outlives its channel.
- Sockets, timers and helper tasks such as retries still need Tokio.
- `serve_connection` runs wherever you poll it, whatever executor you set.

For your own scheduler, implement `Executor`. It receives a future to poll or
drop. The [executor tests](../../pbrs-grpc/tests/custom_executor.rs) have
working examples.

<a id="server-tcp-behavior"></a>

## Next steps

- [Set method timeouts, retries and load balancing](../service-config.md)
- [Budget memory for connections and streams](../resource-budgets.md)
- [Prepare a service for production](production-service.md)
- [Compare settings with Tonic and gRPC-Go](comparison.md)
