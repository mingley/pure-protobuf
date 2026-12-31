# Resolver and subchannel lifecycle contract (DNS-profile detail)

DNS refresh changes future connection picks. It must not change the HTTP
authority, TLS identity, or an already open RPC. This contract explains the
snapshot and lifecycle rules that preserve those guarantees.

Resolver-managed channels now ship through `Channel::connect_uri` and related
constructors. The baseline and FL task references below record the original
design; current implementation lives in `pbrs-grpc/src/resolver/` and
`pbrs-grpc/src/lb/`. See the [gRPC guide](grpc.md) for supported schemes.

**Status:** Coordinator-approved (FL-01, 2026-09-29); detail under the
[channel architecture](decisions/channel-architecture.md) (CH-01, whose
maintainer review gate below is unchanged). **Historical baseline:**
`c19a17d8` on 2026-09-29: `Target` still rejects `dns:///` /
`passthrough:///` / `xds:///` for the `host:port` pool, the opt-in
resolver path (`balance_list` / `balance_channel` / `connect_tls_uri`)
is additive, and `cargo test -p pbrs-grpc --test resolver` is 33/33
green including the t0-t7 timelines.
**Depends on:** RT-03's absolute call deadline and RT-08's bounded drain.
Implementation is split across CH-02 (resolution), CH-04 (`pick_first`) and
CH-03 (`round_robin` selection) in [the task register](plan/world-class/tasks.json);
the old FL-02/FL-03/FL-04 split in [the legacy register](plan/tasks.json) is
superseded by CH-01's scope.

## Boundary and identity

The existing `Channel::connect`, `connect_tls`, `connect_lazy`, and
`ChannelConfig::connections` keep their behavior: one pool for one
`host:port`. The TCP dialer performs DNS only when connecting. `Target` still
rejects `dns:///`, `xds:///`, `https://`, and other URI-shaped strings.

DNS-at-connect is **not** endpoint refresh. It is not a resolver API, and it is
not multi-endpoint balancing. Resolver-managed channels require an explicit
opt-in constructor, such as `Channel::connect_uri`.

Three identifiers must never be conflated:

| Identifier | Source | Can it change when DNS refreshes? |
|---|---|---|
| HTTP/2 `:authority` | Original `Target` or per-clone `Channel::origin` | No. A routing overlay does not change the dial destination or TLS verification name. |
| TLS server name / certificate identity | `ClientTls` configured for this channel | No. Every resolved IP receives the same verified name and `h2` ALPN requirement; an IP result cannot silently become the SNI name. |
| Dial address | A resolved `SocketAddr` (IP and port) | Yes, only for *new* connections selected from a current snapshot. |

The first resolver profile covers one DNS hostname/port and its resolved IP
addresses, not a fleet of unrelated authorities. TLS and HTTP authority stay
stable across updates. Unix sockets and already-connected `from_io` channels
retain their current path and non-redialable semantics.

## Write your own resolver

Implement `ResolverFactory` for a URI scheme. Pass it to one channel with
`ResolverConfig::with_resolver`, or to every channel in the process with
`register_resolver_factory`. The channel's own resolvers are looked up first.

- `ParsedTarget::uri_authority` and `endpoint` split the target. In
  `table://directory:1/prod/greeter` they are `directory:1` and `prod/greeter`.
- `BuiltResolver::spawn` takes the first addresses and an async update loop.
  `publish` replaces the addresses. Open calls stay on their connections.
- `refresh_requested` completes when a connection fails. Look the name up
  again then, and limit how often you do it.
- The HTTP authority is the last path segment. Override
  `ResolverFactory::authority` to change it. TLS still verifies the name in
  `ClientTls`.

The [module documentation](https://docs.rs/pbrs-grpc/latest/pbrs_grpc/resolver/)
has a complete file-based resolver. The
[tests](../pbrs-grpc/tests/custom_routing.rs) cover both ways to register one.

## Choosing a policy before connecting

`ResolverConfig::with_default_service_config(json)` sets the default for
every resolver scheme. A static address list uses it immediately. A valid
DNS choice takes precedence. The DNS-only recovery option below replaces
this setting if called later. Both setters configure the same fallback.

```rust
let resolver = ResolverConfig::static_only()
    .with_default_service_config(r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#);
let channel = Channel::connect_uri("ipv4:127.0.0.1:50051,127.0.0.1:50052", resolver).await?;
```

## DNS service config choices

For a target such as `dns:///api.example.com:443`, publish an A2 TXT record at
`_grpc_config.api.example.com`. The following value routes a new Rust channel
to ready backends in round-robin order. Clients in other languages select
the final, empty service config.

```text
grpc_config=[{"clientLanguage":["rust"],"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}},{"serviceConfig":{}}]
```

The first matching choice wins. The local language identifier is `rust`, matched
without ASCII case sensitivity. `clientHostname` compares the exact OS hostname
on Unix and Windows. An absent or empty selector list matches every client.
An eligible `percentage` from 1 through 99 samples once for that choice on each
lookup. Zero skips it and 100 selects it. An unknown choice key, malformed
selector or missing `serviceConfig` object invalidates the envelope. The channel
validates the contents of the selected object. The older `loadBalancingPolicy`
string also works. A supplied `loadBalancingConfig` list takes precedence.

Each entry in that list must be an object naming one policy. The resolver
selects the first registered policy. An invalid option in that policy rejects
the document, even when a later policy would work. Invalid options in later
policies do not prevent startup or a method-config refresh.
`pick_first` accepts an options object or `null`. Both `{"pick_first":{}}` and
`{"pick_first":null}` use the default address order. If DNS instead selects
`{"pick_first":"wrong"}`, the default constructor returns `InvalidArgument`.
On refresh the channel keeps the last valid method settings and can use newly
resolved addresses.
`Channel::service_config_doc` retains the valid alternatives in preference
order. Direct `ServiceConfig::parse` still validates every supplied payload.
[Native and grpc-go examples](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a2-dns-20261208/README.md#dns-load-balancing-policy-validation)

TXT character-strings within one resource record join before selection. Other
records can carry unrelated attributes. Publish one `grpc_config` attribute
per record set with ASCII JSON (Unicode escapes are supported). Conflicting
attributes fail validation. A lone bare JSON object remains supported for
existing providers. A programmatic `Channel::service_config` continues to take
the inner object directly.

On a successful lookup with no matching choice or absent attribute, the channel
uses the [caller default](#recovering-from-an-invalid-first-dns-config) or
an empty config with `pick_first`. A malformed refresh, a list containing
only unregistered policies or a TXT I/O failure preserves both the last working
method settings and the active picker. The channel can still use new addresses.
The system TXT reader uses one UDP nameserver and rejects truncated answers.

**Changing routing on an open channel** (unreleased). Update the selected
`serviceConfig` in DNS. For example, use
`{"loadBalancingConfig":[{"round_robin":{}}]}` to distribute new calls across
ready backends. Once the channel adopts the update, the same client can use
both backends. Existing streams stay on their original connections until they
finish or the drain grace expires. A method-only update keeps the current
picker and rotation order. A pending pick can retry with a new routing policy
within the original call's deadline and admission limits.

To check a deployment, verify the destinations of actual calls as well as
`Channel::service_config_doc()`. The [native and grpc-go results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a2-dns-20261208/README.md#native-load-balancer-refresh)
show the difference with two backends and a parked stream.
[Upstream A2](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A2-service-configs-in-dns.md) ·
[A21 error handling](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md)

## Recovering from an invalid first DNS config

By default, `Channel::connect_uri` returns `InvalidArgument` for an invalid
first service config. Use that behavior if configuration errors should
stop startup. To keep a long-lived DNS channel running through a bad rollout,
use the following option on unreleased main. Supply your usual `DnsConfig`
refresh bounds as `bounds`.

```rust
let resolver = ResolverConfig::with_dns(bounds)
    .with_dns_service_config_recovery(None);
let channel = Channel::connect_uri("dns:///greeter.example.com:50051", resolver).await?;
```

| First DNS result | With `None` | With `Some(json)` |
| --- | --- | --- |
| Invalid choice list, selected method settings or policy | Channelz reports `TRANSIENT_FAILURE`. Fail-fast RPCs return `Unavailable`. | Use the caller default. |
| No TXT attribute or no eligible choice | Use empty settings and `pick_first`. | Use the caller default. |
| Valid selection, including `{}` | Use the selection. | Use the selection. |
| Address lookup fails or returns no addresses | Construction fails. | Construction fails. |

For a fallback, pass a service config such as
`Some(r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#)`.
The channel validates the JSON even if DNS supplies its own policy.
An explicit `Some("{}")` allows calls during a malformed first response.
`Channel::service_config` is a per-handle override. Use the resolver option
when later DNS updates should take precedence.

With no usable first config, the existing DNS timer keeps refreshing at
`refresh_without_ttl` after successful address lookups. A request with
`set_wait_for_ready(true)` holds its admission permit while waiting. Set a
timeout on that request to bound the wait. Dropping the call or cancelling
its handle also releases the permit. The first usable answer installs a
picker before waking pending calls, even when no address changed.

**Set a local cap if the first call must obey a size limit.** For example,
use `let channel = channel.max_encoding_message_size(16);` before creating
your client. A DNS limit only tightens that cap. A unary request already
waiting for a connection keeps its original limit. When DNS introduced a
16-byte limit, both native and grpc-go sent the waiting 28-byte request
and rejected a fresh copy. With malformed initial DNS, the pinned Go client
ended the call before recovery. See [both test cases and the server counts](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a2-dns-20261208/README.md#limits-on-a-waiting-request).

See the [loopback tests and grpc-go differences](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a2-dns-20261208/README.md#startup-recovery)
for the full comparison.

## Proposed internal interface for FL-02

An injectable resolver returns a full `Resolution` snapshot:

- ordered, deduplicated socket addresses;
- a successful-empty result that is distinct from an error;
- an optional **observed** time to live (TTL).

The internal async provider may use a boxed future per refresh. It needs no
per-RPC allocation and no new runtime dependency. A fake provider and Tokio's
paused clock drive unit tests. The public trait for custom schemes is
[`ResolverFactory`](#write-your-own-resolver).

The system `tokio::net::lookup_host` does not expose a DNS TTL. FL-02 must
report `ttl = None` for that provider and use a caller-specified refresh
interval. It must not invent an authoritative TTL from an IP address or a
socket connection.

Configuration must explicitly bound `min_refresh`, `max_refresh`,
`refresh_without_ttl`, `retry_min`, `retry_max`, and `max_stale`. Reject
zero, overflow, and inverted bounds before starting a task. Clamp a real TTL to
the configured refresh bounds. A failed lookup uses bounded backoff instead of
being treated as an empty answer. No numerical default is approved here.
A failed connection brings the next lookup forward, but never closer than
`min_refresh` to the last one.

Only one refresh task belongs to each resolver-managed channel. Snapshot
publication is atomic and monotonic by generation, with a latest-value
notification rather than an unbounded queue. Simultaneous refreshes cannot
reorder generations. When the last channel owner shuts down, all timer and
lookup work is cancelled; the provider and timer are joinable. Refresh
attempts, connections, pending picks, and queued calls remain subject to the
existing connection, RPC, byte, and deadline budgets.

## Freshness and update rules

- A successful nonempty answer replaces the eligible **new-call** address
  list. Preserve resolver order, deduplicate exact `(IP, port)` entries, and
  treat a changed port as a different endpoint. A repeated identical answer
  does not restart healthy connections or reset their generation.
- A successful empty answer is authoritative. Stop assigning new calls to
  removed addresses immediately. Without wait-for-ready, a new call fails
  `Unavailable`. With wait-for-ready, it waits only until its existing
  absolute deadline. Do not turn empty into a stale-success fallback.
- A lookup failure preserves the last successful addresses only until
  `valid_until + max_stale`. `max_stale = 0` disables reuse. On expiry, no
  stale endpoint is eligible for new calls. The refresh loop continues with
  bounded backoff while the channel lives; no error is reported as a pass.
- Removing an endpoint prevents new picks, but existing streams retain their
  connection until completion or the configured bounded drain expires. A
  committed or in-flight RPC is not migrated or automatically replayed. A
  new replacement connection is admitted only within the global connection
  budget, not a fresh pool of `connections` for each returned IP.
- Preserve IPv4 and IPv6 in provider order. With a bound local address, only
  addresses in its family are eligible. If none remain, report the mismatch
  explicitly instead of retrying an unusable family forever. Without a local
  bind, failed address attempts may try the next current address within the
  *same* absolute dial/call deadline.

The freshness clock is monotonic. A wall-clock jump cannot extend an
expiration. A late response from an older refresh cannot resurrect a removed
address. Resolver-error metadata is low-cardinality; raw addresses must not
become unbounded metric labels.

## Subchannel states and picking

FL-03 introduces one bounded state record per eligible address:
`Idle -> Connecting -> Ready`, with `TransientFailure`, `Draining`, and
`Shutdown` as explicit transitions. A connection generation changes on redial.
A removed address transitions to `Draining`; after its deadline it cannot be
picked. Snapshot changes cannot swap the `SendStream` underneath an already
open RPC.

`pick_first` uses the first ready endpoint in resolver order; a failed or
still-connecting first address may give way to the next eligible address
without creating extra concurrent attempts beyond the dial budget. If none
is ready, a non-waiting call fails. A wait-for-ready call honors its existing
deadline and cancellation signal. FL-04's opt-in `round_robin` advances an
Arc-shared cursor across *ready* endpoints only.

Neither policy retries a committed call. Transparent retry remains limited to
the RT-01/02 proof of non-execution, and future policy retries need FL-06's
separate opt-in budget.

The existing direct channel and external-load-balancer deployment remain
supported. No xDS or service-config URI is implied by this contract.

## Deterministic timelines required before implementation closes

| Time / event | Required new-call behavior | Existing work and invariant |
|---|---|---|
| `t0`: A (IPv4), B (IPv6) arrive | Select by ready state and resolver order, with family filter if bound locally. | TLS verifies the configured name, not A/B's literal IP. |
| `t1`: same A/B snapshot | No needless redial or pick-order reset. | One refresh task and bounded connections remain. |
| `t2`: refresh fails before TTL | Use A/B only within the explicit stale budget; retry with capped backoff. | No false successful empty answer or deadline reset. |
| `t3`: stale deadline expires | New calls fail or wait under their own absolute deadline. | Already-open streams are not replayed. |
| `t4`: successful empty snapshot | No stale new picks, even if an old socket is still healthy. | Old streams drain within their grace period. |
| `t5`: B returns; A removed during an A stream | New calls use B only once ready. | A stream completes or is terminated by the bounded drain, never migrated. |
| `t6`: caller cancels during DNS/backoff | No further dial for that call; release permits promptly. | Resolver may continue for other channel owners. |
| `t7`: last channel owner shuts down | No refresh, reconnect or subchannel task remains. | Quiescent task/connection/byte counters are observed. |

FL-02 must prove these timelines with a fake resolver and fake clock,
including TTL absence, errors, duplicate addresses, empty answers, and
IPv4/IPv6 filtering.

FL-03 added real loopback and pinned-peer `pick_first_unary` evidence:
`tests/resolver.rs` covers stick, failover, drain, backoff, shuffle, TLS, plus
a port of grpc-go@dd51b1c9 `DoPickFirstUnary`. FL-04 added distribution and
churn evidence: exact rotation thirds, dead-backend skip, 3-phase
remove/recover, all-down fail-fast, and reconcile no-leak unit tests.

The FL-05 official ~540-second backoff exercise is **not** replaced by the
short fake-clock timeline.

**Review gate:** The maintainer must approve the refresh/staleness bounds,
state transitions and opt-in API before this detail closes CH-01 or
unblocks CH-02. A design note is not production or official-gate evidence.
