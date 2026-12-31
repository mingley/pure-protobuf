# Route calls with xDS

Use xDS when a control plane, such as one built for Envoy, decides where calls
go. An `xds:` channel gets its routes, clusters, endpoints and load balancing
policies from the control plane, which can change them while the channel is in
use. [Servers](#serve-with-xds) can take TLS settings and access rules from it too.

If you only need DNS and client-side balancing, use a
[resolver target](../resolver-contract.md) instead.

**On this page**

- [Enable the feature](#enable-the-feature)
- [Connect](#connect)
- [Set up credentials](#set-up-credentials)
- [Report load](#report-load)
- [Serve with xDS](#serve-with-xds)
- [See the current configuration](#see-the-current-configuration)
- [Record metrics](#record-metrics)
- [Limits](#limits)

## Enable the feature

```toml
pbrs-grpc = { version = "0.2", features = ["xds"] }
```

The feature adds one direct dependency, the pure Rust `regex` crate. Without
the feature, `xds:` targets are rejected.

## Connect

Point `GRPC_XDS_BOOTSTRAP` at a bootstrap file, or put the document itself in
`GRPC_XDS_BOOTSTRAP_CONFIG`:

```json
{
  "xds_servers": [{
    "server_uri": "control-plane.example:18000",
    "channel_creds": [{"type": "insecure"}]
  }],
  "node": {"id": "client-1"}
}
```

Then connect to the service by name:

```rust,ignore
use pbrs_grpc::resolver::ResolverConfig;
use pbrs_grpc::Channel;

let channel = Channel::connect_uri("xds:///greeter.example", ResolverConfig::static_only()).await?;
let client = GreeterClient::new(channel);
```

To supply the document from code, use `XdsBootstrap::from_json` with
`ResolverConfig::with_xds_bootstrap`. A complete client is in
[`examples/xds_client.rs`](../../pbrs-grpc/examples/xds_client.rs).
Clients that tonic generates also accept the channel, with the `tonic` feature.

`connect_uri` waits for the first configuration. If the control plane is
unreachable or does not know the service, it still returns a channel. Calls
then fail with `UNAVAILABLE` and the reason, and recover when the control
plane does. After that, losing the control plane leaves the last
configuration in place.

<a id="credentials"></a>

## Set up credentials

### To the control plane

The bootstrap `channel_creds` protect the connection to the control plane.
`insecure` and `tls` are supported. `tls` reads `ca_certificate_file`,
`spiffe_trust_bundle_map_file`, `certificate_file` and `private_key_file`, and
uses the bundled public roots when it names no trusted certificates. Files are
read again for every new connection. The control plane's certificate must be
valid for its host name, also with a SPIFFE bundle map. A server
with `tls` can also list `call_creds` of type `jwt_token_file`.

### To backends

A cluster with a TLS `transport_socket` gets TLS connections with the
settings the control plane sent, whichever function you connect with. Other
clusters use what you connect with: plaintext for `connect_uri`, or your TLS
settings for `connect_tls_uri`.

Certificates come from `file_watcher` providers in the bootstrap document:

```json
"certificate_providers": {
  "default": {
    "plugin_name": "file_watcher",
    "config": {
      "ca_certificate_file": "/etc/certs/ca.pem",
      "certificate_file": "/etc/certs/client.pem",
      "private_key_file": "/etc/certs/client.key",
      "refresh_interval": "600s"
    }
  }
}
```

A new connection reads the files again once they are older than
`refresh_interval`. If one cannot be read then, its last good version stays in
use. `system_root_certs` uses the operating system's roots with the
`native-roots` feature, and the bundled public roots without it.

`spiffe_trust_bundle_map_file` replaces `ca_certificate_file` with a
[SPIFFE bundle map](tls.md#spiffe-trust-domains). A peer then needs exactly one
SPIFFE ID, and is checked against the certificates of that ID's trust domain.
If both files are named, the CA file is ignored, even when the map cannot be
read. The `GRPC_EXPERIMENTAL_XDS_MTLS_SPIFFE` variable of other
implementations has no effect here.

A backend is accepted when its certificate chains to the CA and matches
`match_subject_alt_names`, or matches the SNI with
`auto_sni_san_validation`. With neither, any certificate from that CA is
accepted, and `system_root_certs` is rejected because every public site would
pass. A cluster is also rejected if it asks for anything else this client
cannot enforce, such as certificate hashes or a CRL. It is never contacted in
plaintext instead.

<a id="load-reports"></a>

## Keep a session on one backend

A `stateful_session` filter in the listener sends all calls of a session to
the backend that took the first one. The session lives in a cookie that the
control plane names:

```json
{
  "name": "envoy.filters.http.stateful_session",
  "typed_config": {
    "@type": "type.googleapis.com/envoy.extensions.filters.http.stateful_session.v3.StatefulSession",
    "session_state": {
      "name": "cookie",
      "typed_config": {
        "@type": "type.googleapis.com/envoy.extensions.http.stateful_session.cookie.v3.CookieBasedSessionState",
        "cookie": {"name": "session", "path": "/shop.Cart", "ttl": "3600s"}
      }
    }
  }
}
```

The channel keeps no cookies itself. Take `set-cookie` from the response
metadata, and send its `name=value` part as `cookie` with later calls:

```rust,ignore
let response = client.add_item(Request::new(item)).await?;
if let Some(cookie) = response.metadata().get("set-cookie") {
    let pair = cookie.split(';').next().unwrap_or_default();
    session = Some(pair.to_owned());
}

let mut request = Request::new(item);
if let Some(session) = &session {
    request.metadata_mut().insert("cookie", session)?;
}
```

A response has `set-cookie` only when the session is new or has moved. An
error status from a backend has it too. All call types, retries and tonic
clients follow the session. With weighted clusters, a session also stays in
its cluster while the route still names that cluster.

A session moves when its backend is removed, ejected or cannot be reached.
`common_lb_config.override_host_status` lists the health states in which a
backend keeps its sessions. The default is `UNKNOWN` and `HEALTHY`. Add
`DRAINING` to let a backend finish its sessions while new ones go elsewhere.

Routes, virtual hosts and weighted clusters can replace the filter's settings
or disable it with `StatefulSessionPerRoute`.

## Place endpoints on the hash ring

`ring_hash` places each endpoint by its address. Give an endpoint a key to
keep its share of the ring when its address changes:

```json
"metadata": {"filter_metadata": {"envoy.lb": {"hash_key": "shard-7"}}}
```

To ignore these keys, set the environment variable
`GRPC_XDS_ENDPOINT_HASH_KEY_BACKWARD_COMPAT=true`.

## Trust the control plane with more

These `server_features` in the bootstrap document change what a server's
resources can do:

| Feature | Effect |
| --- | --- |
| `trusted_xds_server` | A route with `auto_host_rewrite` sends each endpoint's `hostname` as the `:authority`. |
| `fail_on_data_errors` | A deleted resource, or a bad update to one, stops the calls that need it. Without this, a bad update leaves the last good version in place. |
| `ignore_resource_deletion` | A deleted listener or cluster stays in use. `fail_on_data_errors` overrides this. |

`Channel::origin` comes before `auto_host_rewrite`. If the application
supplied the TLS settings, a `hostname` other than the name they verify fails
the call.

## Report load

A cluster with `lrs_server: {self: {}}` has its load reported to the server
that sent it, at the interval that server asks for (at least one second). Each
report has the calls per locality that were started, are in progress, succeeded
and failed, and the requests dropped by overload policies and circuit breakers.
A call that its caller cancels counts as failed.

`lrs_report_endpoint_metrics` adds metrics that backends send in ORCA
trailers: `cpu_utilization`, `mem_utilization`, `application_utilization`,
`named_metrics.<name>` or `named_metrics.*`.

Reports use a connection of their own. Losing it does not affect calls, and
the counts go out when it comes back. A cluster removed in the meantime is not
reported.

<a id="servers"></a>

## Serve with xDS

`Router::serve_xds` and `Server::serve_xds` take TLS settings, routes and
access rules from the control plane:

```rust,ignore
use pbrs_grpc::xds::{ServingMode, XdsServerConfig};
use tokio::net::TcpListener;

let listener = TcpListener::bind("0.0.0.0:50051").await?;
let xds = XdsServerConfig::new().on_mode_change(|address, mode| match mode {
    ServingMode::Serving => println!("{address}: serving"),
    ServingMode::NotServing(why) => println!("{address}: {}", why.message()),
    _ => {}
});
router.serve_xds(listener, shutdown, xds).await?;
```

A complete server is in
[`examples/xds_server.rs`](../../pbrs-grpc/examples/xds_server.rs). The
bootstrap document also needs a name for the listener resource. `%s` stands
for the listening address:

```json
"server_listener_resource_name_template": "grpc/server?xds.resource.listening_address=%s"
```

### When the server accepts connections

The server closes connections until it has a usable listener,
and again if the listener is deleted. A listener is usable only if its address
is the one the server listens on. `on_mode_change` reports each change and its
reason. Losing the control plane leaves the last configuration in place.

### How updates apply

Changed routes apply to open connections at once. A changed
listener applies to new connections. Older ones stop taking new calls, and
have `update_grace` (ten minutes by default) to finish the calls they have.

### TLS, routes and access rules

**TLS.** A filter chain with a `DownstreamTlsContext` uses the
`file_watcher` providers described [above](#to-backends), and can require
client certificates. A chain without one uses `XdsServerConfig::fallback_tls`,
or plaintext if you did not set it.

**Routes.** Every request must match a route with `non_forwarding_action`.
Others fail with `UNAVAILABLE`.

**Access rules.** The RBAC HTTP filter allows or denies requests by path,
headers, addresses and client certificate names, before interceptors run. A
route or virtual host can override it. Refused requests fail with
`PERMISSION_DENIED`. Audit loggers are the ones the
[`authz` module](../../pbrs-grpc/src/authz.rs) registers.

### Server limits

- Filter chains match on addresses, source type and source ports. A chain
  that also asks for a server name, ALPN or destination port never matches.
- RBAC rules cannot use CEL conditions, `matcher`, or the headers `:scheme`,
  `grpc-*` and `*-bin`. A listener with such a rule is rejected.
- Only TCP listeners work. Per-core listeners and Unix sockets do not.

## See the current configuration

`Router::add_admin_services` mounts channelz and the client status service
(CSDS), for tools such as `grpcdebug`. The status service lists every resource
the process has asked for, with its version, its contents and the reason for
the last rejection. It covers `xds:` channels and xDS servers.
`XdsStatusService` mounts it alone.

These services show the configuration and connections of the whole process.
Serve them on an address that only operators can reach.

<a id="metrics"></a>

## Record metrics

With the `otel` feature, `otel::xds::observe(&meter)` records the
`grpc.xds_client.*` instruments of
[gRFC A78](https://github.com/grpc/proposal/blob/master/A78-grpc-metrics-wrr-pf-xds.md):
whether each control plane is connected, how often one failed, and how many
resources were accepted, refused or are in use. Call it once per meter
provider. It covers every `xds:` channel and xDS server in the process.

[Handshake reports](tls.md#watch-handshakes) set on the `ClientTls` given to
`connect_tls_uri`, or on `XdsServerConfig::fallback_tls`, also cover the
connections whose TLS settings come from the control plane.

`otel::Metrics` and `otel::channel::observe` can also name the cluster and the
locality of each attempt and connection. Turn on the labels
`grpc.lb.backend_service` and `grpc.lb.locality` as shown in
[Use OpenTelemetry](operations.md#use-opentelemetry).

## Limits

- A regular expression may compile to at most 1 MiB. A resource with a larger
  or invalid one is rejected, and the last good version stays in use.
- A call from a tonic client is retried only while its request so far is at
  most 4 MiB.
- Clusters under one aggregate cluster must have the same TLS settings.
- `auto_host_sni` works for LOGICAL_DNS clusters. EDS endpoints use `sni`.
- Circuit breaking and drops do not apply to aggregate clusters. The smallest
  `per_host_thresholds.max_connections` of its members applies to all of them.
- `lrs_server` can only be `self`. A cluster with another value is rejected.
- LOGICAL_DNS clusters need DNS bounds from `ResolverConfig::with_dns`.

The [gRFC matrix](../grfc.md) lists the state of each xDS proposal.

## Next steps

- [Set method timeouts and retries](../service-config.md) without a control plane
- [Tune connections](transport-controls.md)
- [Add health checks, metrics and traces](operations.md)
