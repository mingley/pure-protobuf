# gRFC Coverage

This matrix tracks implementation coverage for gRPC Request for Comments
(gRFCs). It is a feature inventory, not a claim that every upstream
qualification suite has passed. See [project status](status.md) for those
gates. Language-specific (`L`) and process (`P`) proposals are out of scope.

The audit compared all 90 cross-language (`A`) and two protocol (`G`) files in
[grpc/proposal at 80f4562](https://github.com/grpc/proposal/tree/80f4562cb5f659ab4c7c4ba07e83d9d29b495009)
with the IDs below. An upstream file may still be a draft. Recheck amendments
to existing proposals as well as newly merged IDs. The [gap audit](gap-audit.md#grpc-client-and-server)
connects these feature rows to SDK parity and production tests.

## How to read the matrix

- **shipped:** implemented and tested;
- **partial:** a subset ships;
- **in progress:** committed work is underway;
- **planned:** tracked without a shipping implementation;
- **boundary:** deliberately not in the kernel, with the reason recorded.

## Core RPC behavior

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A6 | Client retries | partial | [Transparent retry](guides/transport-controls.md#can-an-open-stream-finish-when-another-call-retries), unary policy retry and hedging, and pre-commit server-streaming policy retry ship. All four native call shapes share the retry budget. Native, grpc-go and grpcio agreed on [single-channel recovery](evidence/grpc-outage-retry/README.md). [Two independent channels to the same address](evidence/grpc-outage-load/README.md) each allowed seven retries during a 32-call outage. [Large requests above the replay limit](evidence/grpc-replay-throttle-20261212/README.md#overlapping-a-large-and-a-small-call) can leave fewer retries for later calls than in grpc-go or grpcio. A [server refusal on an unconfigured method](service-config.md#why-did-a-server-refusal-affect-another-method) can suppress a later retry, including after the logger runs. [Accepted unary replies](service-config.md#can-retry-throttling-delay-an-accepted-unary-reply) restore credit without waiting for retry admission. After expiry, [reading saved trailers](evidence/grpc-message-cancel/deadline.md) or [reading a completed empty response](evidence/grpc-message-cancel/deadline.md#when-the-response-ends-in-the-initial-headers) preserves a single success credit. [Cancellation during response decoding](service-config.md#what-if-i-cancel-during-response-decoding) neither spends nor restores tokens, including [when an upload is blocked](service-config.md#why-did-a-blocked-send-return-cancelled). Native client uploads can replay bounded input after a retryable trailers-only failure, even with the sender open. Ordinary headers commit. A [qualifying unary error after a reply](service-config.md#what-if-i-cancel-while-the-client-logs-a-trailer) debits the shared budget without replay. After a resolver update, [overlapping unary calls](service-config.md#which-retry-policy-applies-to-calls-already-in-flight) keep their starting policies and share the rescaled budget. [Pinned grpc-go](evidence/grpc-a6-throttle-20261207/README.md#what-changes-when-the-retry-budget-is-refreshed) starts the new budget full. An explicit empty retry status list with a receive timeout retries stalled attempts and propagates prompt peer errors. For bounded bidirectional calls, native, grpcio and grpc-go retry a trailers-only failure with closed or open senders. All three stop on ordinary headers or a reply. Their replacement handlers read the [next write after a rejection](evidence/grpc-a6-bidi-replay/README.md#retrying-with-an-open-sender) in order. On [client uploads rejected before EOF](evidence/grpc-a6-closed-upload-replay-20261207/README.md#when-the-server-rejects-an-open-upload), all three delivered the saved messages and the next write. The retry can start at different times while the sender is idle. Upload receive-timeout retries remain open. [Bidirectional retry comparison](evidence/grpc-a6-bidi-replay/README.md) · [Timeout-only behavior across three SDKs](evidence/grpc-a6-timeout-only-20261207/README.md) · [Status-code syntax across three clients](evidence/grpc-a6-status-codes-20261207/README.md) · [Closed and live upload replay](evidence/grpc-a6-closed-upload-replay-20261207/README.md) · [Retry contract](retry-contract.md) · [Streaming inputs against grpcio and grpc-java](evidence/grpc-a6-request-stream-throttle-20261207/README.md) · [Sequential attempts](evidence/grpc-a6-throttle-20261207/README.md) · [Server streams](evidence/grpc-a6-stream-throttle-20261207/README.md) · [Hedging](evidence/grpc-a6-hedge-throttle-20261207/README.md) |
| A8 | Client-side keepalive | partial | [Client keepalive](guides/transport-controls.md#when-the-server-reports-too-many-pings) supports idle controls and backs off on `ENHANCE_YOUR_CALM` with `too_many_pings`. [Reconnect tests](../pbrs-grpc/src/keepalive.rs) exercise fixed and adaptive timers. Native server enforcement and A8 default alignment remain open. [A8 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A8-client-side-keepalive.md) |
| A9 | Server-side connection management | shipped | `max_connection_age`/`idle`, GOAWAY drain, `serve_with_shutdown`. |
| A15 | Promote reflection | shipped | `grpc.reflection.v1` server. |
| A17 | Client-side health checking | partial | Server `Check`/`Watch`/`HealthReporter` plus client gating: per-subchannel same-conn Watch, unhealthy skips rotation (RR) / fails over (PF), UNIMPLEMENTED treated healthy, service-config opt-in with channel switch (CH-05). [CH-05a](evidence/grpc-health-config/README.md) checks null and invalid health settings against grpc-go and tests last-valid DNS policy retention. CH-05b records a Channelz error and emits an error event when Watch returns UNIMPLEMENTED. DNS and balanced endpoints keep serving. Cross-SDK live fallback remains open. [Health Watch tests](../pbrs-grpc/tests/lb_health.rs) · [A17 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A17-client-side-health-checking.md#L123-L129) |
| A90 | Health `List` method | shipped | `Health::list`. |
| A18 | TCP user timeout | shipped | Native Linux channels and accepted TCP sockets derive `TCP_USER_TIMEOUT` from the HTTP/2 PING acknowledgement timeout when keepalive is enabled. A positive environment setting overrides the derived value. The explicit channel option takes precedence, including zero to restore the kernel default. [Socket tests](../pbrs-grpc/src/tcp.rs) · [Transport controls and platform scope](guides/transport-controls.md) |
| A61 | IPv4/IPv6 dualstack backends | partial | `pick_first` interleaves families, staggers full handshakes and selects the first READY connection. The delay defaults to 250 ms. After `f1677ea`, [`happy_eyeballs_delay`](guides/transport-controls.md#race-resolved-addresses) makes it configurable in the gRFC's 100 ms–2 s range. The [resolver snapshot](../pbrs-grpc/src/resolver/snapshot.rs) still exposes a flat address list. Multi-address endpoint groups and RFC 6724 destination sorting remain open. [A61 proposal](https://github.com/grpc/proposal/blob/master/A61-IPv4-IPv6-dualstack-backends.md) |
| A101 | SNI setting and SNI/SAN validation | partial | `ClientTls` constructors take an explicit server name for SNI and certificate verification, independent of the dial address. xDS-driven name handling is not implemented. |
| A105 | `max_concurrent_streams` connection scaling | planned | Grow the pool when the server lowers the stream cap. |
| G1 | True binary metadata | boundary | [Draft extension](https://github.com/grpc/proposal/blob/master/G1-true-binary-metadata.md): negotiation of setting `0xfe03` and NUL-prefixed wire values are absent. CH-09 tested ordinary base64 metadata with grpc-go and C++. The [base protocol](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md#requests) permits comma-joined binary headers. |

## Name resolution, balancing, routing

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A2 | Service configs in DNS | partial | A single `grpc_config=` TXT attribute selects an ordered choice for the Rust language, exact OS hostname and integer percentage. Split strings in one RR join, and separate attributes stay independent. Two native backends and pinned grpc-go routed real calls. The system reader has one UDP nameserver and no TCP fallback for truncated responses. [Publishing example](resolver-contract.md#dns-service-config-choices) · [Peer results](evidence/grpc-a2-dns-20261208/README.md) · [A2](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A2-service-configs-in-dns.md) |
| A10 | Avoid grpclb/service-config for localhost and IP literals | shipped | Literals resolve statically without DNS; localhost and literals skip TXT (`skips_txt_lookup`). |
| A21 | Service-config error handling | partial | A malformed refresh or an ordered list containing only unregistered policies preserves the last working method config and picker while new addresses remain usable. [Opt-in startup recovery](resolver-contract.md#recovering-from-an-invalid-first-dns-config) keeps a channel alive through an invalid first config. A supplied default handles that failure. A missing or unmatched choice restores the supplied default or empty settings. Existing constructors retain eager errors. [Six startup cases with grpc-go differences](evidence/grpc-a2-dns-20261208/README.md#startup-recovery) cover unary calls (CH-03c). During a [delayed connection](evidence/grpc-a2-dns-20261208/README.md#limits-on-a-waiting-request), native and Go both kept the waiting unary call's request limit. With invalid initial DNS, only opt-in native recovery held the call (CH-03e). Streaming and TLS startup remain unqualified. [Native and Go controls](evidence/grpc-a2-dns-20261208/README.md#dns-load-balancing-policy-validation) · [Default and no-match transitions](evidence/grpc-a2-dns-20261208/README.md#initial-resolution-and-refresh) · [A21](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md) |
| A24 | LB policy config | partial | At startup and on refresh, invalid options in the first registered policy reject the document. The selected `pick_first` accepts an object or `null`. A string, number, boolean or array rejects the update and preserves the previous method settings. Later unused payloads are ignored (CH-03d). The legacy name applies when the modern list is absent. Native requires single-policy objects throughout the list. On a live channel, new calls follow `pick_first` → `round_robin` → `pick_first` while an existing stream drains. Changing a `ring_hash` setting also wakes a pending pick (CH-03b). [Ordered-list peer cases](evidence/grpc-a2-dns-20261208/README.md#dns-load-balancing-policy-validation) · [Selected payload cases](evidence/grpc-a2-dns-20261208/README.md#selected-pick_first-payloads) · [Native and Go routing results](evidence/grpc-a2-dns-20261208/README.md#native-load-balancer-refresh) · [A24](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A24-lb-policy-config.md) |
| A62 | pick_first | partial | Sticky first-ready selection, in-order TF failover, shuffleAddressList, 1s×1.6^r±20%/120s-cap backoff (`lb/pick_first.rs`, FL-03). Configuring this policy from an xDS server remains open. [Native pick_first](../pbrs-grpc/src/lb/pick_first.rs) · [A62 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A62-pick-first.md) |
| A113 | pick_first weighted shuffling | partial | Efraimidis–Spirakis `u^(1/weight)` sort under `shuffleAddressList` with per-endpoint weights defaulting to 1 (CH-04). CDS-side normalized weight computation arrives with xDS. Deriving endpoint weights from CDS remains open. [Native weights](../pbrs-grpc/src/lb/pick_first.rs) · [A113 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A113-pick-first-weighted-shuffling.md) |
| round_robin | (core policy, no gRFC number) | shipped | Strict rotation over ready endpoints, per-address backoff, graceful drain on removal, and optional client-side health gating (`lb/round_robin.rs`, CH-05). |
| A58 | Client-side weighted round robin | partial | EDF scheduler over ORCA weights (`lb/wrr.rs`, CH-06): UpdateWeight/GetWeight with blackout/expiration, lazy rebuilds (period/ready-set/weight-move), <2 weighted degrades to RR, error penalty, health gating; per-call ingestion in unary/hedged loops, OOB pump per subchannel (UNIMPLEMENTED stops silently). WRR config snapshots at channel build; streaming per-call ingestion deferred to OOB. Streaming per-call reports and live policy reconfiguration remain open. [WRR policy](../pbrs-grpc/src/lb/wrr.rs) · [A58 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A58-client-side-weighted-round-robin-lb-policy.md) |
| A114 | WRR metric names for computing utilization | shipped | `metricNamesForComputingUtilization` parsed + max-over-hits selection with A58 app-then-cpu fallback (`orca::utilization`, CH-06). |
| A42/A76 | Ring hash LB policy | partial | `lb/ring_hash.rs` (CH-07): vendored seeded XXH64 (Go-verified vectors), grpc-go-identical ring build (`key_idx` entries, normalized scale, sorted), hash walk with failover locality, `requestHashHeader` (validated, `-bin` rejected) with random-hash fallback, fail-fast without a hash source, health gating + backoff. `ring_hash_experimental` alias normalized at parse. Endpoint weights all 1 (xDS attributes lane). Resolver addresses have equal weights here. xDS route hash selection and A76's explicit endpoint hash key remain open. [Ring construction](../pbrs-grpc/src/lb/ring_hash.rs) · [A42 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A42-xds-ring-hash-lb-policy.md) · [A76 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A76-ring-hash-improvements.md) |
| A56 | Priority LB policy | partial | `lb/priority.rs` (CH-08): lazy named children with named-slot decoupling, P0-first/pending-hold/CONNECTING/last-child selection, 10s failover + 15m deactivation timers evaluated lazily (no background tasks), atomic config updates, flat resolver updates feed P0 (per-priority membership via `update_priorities` until resolvers carry hierarchy), sync hash-header derivation for ring children, full signal delegation. E2E: `tests/lb_priority.rs` (serving, dead-skip, ring affinity); exact timelines in fake-clock unit tests. Hierarchical resolver-address routing remains open. [Priority policy](../pbrs-grpc/src/lb/priority.rs) · [A56 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A56-priority-lb-policy.md) |
| A115 | Remove priority-LB child-policy cache | boundary | The proposal explicitly targets Java and Go. The Rust priority policy already destroys a child removed from its configuration. [Native policy](../pbrs-grpc/src/lb/priority.rs) · [A115 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A115-remove-priority-lb-child-policy-cache.md) |
| A68 | Random subsetting | shipped | `lb/subset.rs` (CH-07): seeded-XXH64 rendezvous top-N (grpc-go construction), first-registered child via shared `instantiate()`, full delegation (pick/hash/health/ORCA/OOB/load-track); nesting parse-rejected. |
| A5/A26 | grpclb in DNS / selection | boundary | Superseded by xDS; not implemented. |

## Proxies and transports

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A1 | HTTP CONNECT proxy support | shipped | Env-driven CONNECT tunneling (`HTTPS_PROXY`/`NO_PROXY` with uppercase-wins, `*`/suffix/IP/CIDR bypass, basic auth, TLS end-to-end above the tunnel) consulted on every dial (`proxy.rs`, CH-09). `tests/proxy.rs` 7/7. No per-channel config surface yet. |
| A86 | xDS HTTP CONNECT | planned | With the xDS client. |
| G2 | HTTP/3 protocol | boundary | QUIC transport is a separate transport project, not this kernel. |

## Retries, hedging, overload (client policy)

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A6 hedging | Hedging (part of A6) | partial | Opt-in unary `hedgingPolicy` is bounded by `maxAttempts`. Initial response headers select one winner and cancel competing attempts. A qualifying failure debits its own attempt. At or below half the budget the native client stops new hedges and waits for outstanding attempts. Streaming hedging remains open. [Native and official-client observations](evidence/grpc-a6-hedge-throttle-20261207/README.md) |
| A44 | xDS retry | planned | With the xDS client (route-level retry policy). |
| A45 | Retry stats | planned | Per-call retry attempt counters. |
| A96 | Retry OTel stats | planned | With OTel metrics. |

## Observability

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A3 | Channel tracing | shipped | Bounded per-entity channel traces in the channelz registry; descriptions are capped and owner drop unregisters entities (`channelz::Trace`, `DEFAULT_MAX_TRACE_EVENTS`, `tests/channelz.rs`). |
| A14 | Channelz | shipped | Process-global registry for channels, subchannels, servers and sockets plus `grpc.channelz.v1.Channelz` service (`ChannelzService::shared_global`, `tests/channelz.rs`). |
| A16 | Binary logging | partial | `binlog::{BinaryLogger, BinaryLogFilter, Sink}` on `Channel`, `Server` and `Router`. Native TCP tests check one entry per segmented message in both directions, including full, five-byte and zero-byte capture. `{h;m}` captures complete headers and messages. [Client cancellation tests](service-config.md#who-cancelled-the-server-stream) distinguish a peer `CANCELLED` trailer from a local `Cancel`, including a trailers-only rejection during upload. A local cancellation during a blocked unary or server-streaming upload logs once. [Closed uploads](service-config.md#why-did-a-reset-upload-log-a-server-trailer) preserve the selected peer trailer across HTTP/2 `CANCEL` and `NO_ERROR` resets. [Cancellation during a response message](service-config.md#what-if-i-cancel-while-the-client-logs-a-response-message) returns a local error on all four native call shapes for a valid reply. [Decoder cancellation tests](evidence/grpc-message-cancel/decoder.md) check one `Cancel` and no synthetic `ServerTrailer`. [Late logging callbacks](service-config.md#can-logging-change-a-peer-error-into-a-timeout) preserve selected peer errors on direct calls. [Upload retry tests](../pbrs-grpc/tests/telemetry/peer_expiry.rs) preserve the selected error when logging crosses expiry after negative pushback or the last allowed attempt. Native clients log the connected TCP peer once on the first incoming header or trailers-only response, including balanced endpoints and the immediate CONNECT proxy. Generic I/O has no known socket address. [Sequential retries](service-config.md#what-does-a-retry-look-like-in-the-log) log the request once across all four native RPC shapes, including new writes after a live replay. [Two-backend tests](../pbrs-grpc/tests/policy_retry/binlog.rs) verify that only the selected response supplies the trailer and peer address. [Unary hedges](evidence/grpc-a16-hedge-20261212/README.md) log one request and the selected response and peer. Tests cover [early upload rejections and replacement writes](../pbrs-grpc/tests/hedge_binlog_order/response.rs) and [cancellation with blocked callbacks](../pbrs-grpc/tests/hedge_binlog_order.rs). The upload loop logs a queued sender failure only when it reaches it. [During a bidi reply](service-config.md#what-if-my-upload-fails-during-a-reply), a reached `StreamSender::fail` logs one `Cancel`. An encoding error can reset the stream without a final log entry. [Already received trailers](service-config.md#why-did-servertrailer-follow-cancel) can still produce `ServerTrailer` after `Cancel` on the same call. [Trailers in flight at reset](service-config.md#can-the-server-finish-successfully-while-my-upload-fails) produced no trailer event or retry adjustment in the native bidi tests, even with [one frame already read](service-config.md#what-if-the-final-status-spans-several-frames). [Live uploads](service-config.md#who-cancelled-a-client-streaming-or-bidi-upload) distinguish local cancellation from a peer `CANCELLED` before response headers and after one bidi reply. [Rust and Go clients against grpc-go](evidence/grpc-a16-live-cancel-20261212/README.md#after-the-first-bidi-reply) show why status alone cannot identify who cancelled. [Balanced peers](../pbrs-grpc/tests/resolver.rs) · [Plaintext and TLS proxy peers](../pbrs-grpc/tests/proxy.rs) Incoming request, response and trailing headers preserve full `grpc-trace-bin` values, even at a zero-byte limit. Other pairs share one key-plus-value budget per event. Native and grpc-java can admit a smaller pair after an oversized pair. grpc-go stops at the first overflow for initial headers. [153 native and Java records from real RPCs](evidence/grpc-a16-header-budget-20261207/README.md) · [grpc-java metadata accounting](https://github.com/grpc/grpc-java/blob/v1.86.0/services/src/main/java/io/grpc/protobuf/services/BinlogHelper.java) · [Official metadata rules](https://github.com/grpc/grpc-proto/blob/813330824839bfdd3abc52f41807095c0de2ec19/grpc/binlog/v1/binarylog.proto#L163-L184) · [grpc-go header budget](https://github.com/grpc/grpc-go/blob/v1.79.2/internal/binarylog/method_logger.go#L104-L131) [Trace headers and trailers against grpcio in both directions](evidence/grpc-a16-trace-peer-20261207/README.md) · [24 segmented message records against a grpcio wire peer](evidence/grpc-a16-segmented-peer-20261207/README.md) · [Binary log and official-schema tests](../pbrs-grpc/tests/binlog.rs) · [Unary cancellation notes](evidence/unary-binlog-cancellation-20261110.md) |
| A38 | Admin interface API | planned | Admin server exposing channelz/CSDS. |
| A40 | CSDS support | planned | With the xDS client. |
| A59 | Audit logging | shipped | `authz::{AuditEvent, AuditLogger, AuditLoggerFactory, StdoutAuditLogger}` + `register_audit_logger_factory`; `audit_logging_options` (NONE/ON_DENY/ON_ALLOW/ON_DENY_AND_ALLOW, `is_optional`); records are exactly the five A59 fields + timestamp, no metadata (OB-03). |
| A66 | OTel stats | partial | Optional `otel` feature: `otel::Metrics` observer records client attempt started/duration, call duration, and server started/duration with method/target/status labels (GF-01, `tests/otel.rs`). The four client/server compressed message-size histograms are deferred. [Instrument inventory](../pbrs-grpc/src/otel/mod.rs) · [A66 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A66-otel-stats.md) |
| A72 | OpenTelemetry tracing | partial | `ClientTracing` injects W3C context and `ServerTracing` extracts repeated `tracestate` fields in wire order. Both preserve a valid trace parent when a vendor key repeats among the first 32 supported members. OpenTelemetry Rust 0.31 cannot represent a 14-byte system ID. Automatic client spans, terminal streaming spans, error-path status attributes and `grpc-trace-bin` propagation remain open. [Native TCP tests](../pbrs-grpc/tests/otel_trace.rs) · [grpcio wire order](evidence/grpc-w3c-tracestate-20261207/grpcio-native/README.md) · [Duplicate keys, direct injection and 33-member controls](evidence/grpc-w3c-tracestate-20261207/duplicates/README.md) |
| A78 | gRPC metrics for WRR/PF/xDS | partial | WRR hooks ship: `weights_snapshot` + `WrrStats` (accepted/ignored/rebuilds) for polling (CH-06). OTel instrument mapping rides the OTel bridge (A66); pick_first/xDS instruments with their lanes. |
| A79 | Non-per-call metrics architecture | planned | With the OTel bridge. |
| A80 | TCP telemetry | partial | Per-connection socket addrs + handshake timing ride the TLS handshake observer (`TcpStats` in `tls.rs`, GF-06). Kernel TCP_INFO (RTT/cwnd/retransmits) is a boundary: no safe API in `socket2` 0.6 and `tls.rs` is `forbid(unsafe_code)`. |
| A94 | Subchannel OTel metrics | partial | Connection-attempt counters ride `on_reconnect`, which fires for redials only; initial dials stay invisible until the pool gains dial hooks (GF-01b). |
| A96 | Retry OTel stats | planned | With retry stats. |
| A108 | OTel custom per-call labels | partial | Static channel-level attributes via `with_custom_attributes`; dynamic per-RPC values need a tags channel (GF-01b). |
| A118 | TLS telemetry | partial | `ServerTls`/`ClientTls::with_handshake_observer` delivers `TlsHandshakeInfo` (version, suite, resumed, ALPN, peer cert count, duration) after every successful handshake; failures are not reported (GF-06, in-`tls.rs` tests). Failure outcomes, the two named handshake counters and their labels remain open. [TLS integration](../pbrs-grpc/src/tls.rs) · [A118 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A118-tls-telemetry.md) |

## Security

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A29 | xDS TLS security | planned | With the xDS client (SDS-delivered roots/identities). |
| A41 | xDS RBAC | planned | RBAC filter from xDS route config. |
| A43 | gRPC authorization API | shipped | `authz::{Policy, StaticDataProvider, FileWatcherProvider, AuthzInterceptor}`; `Server`/`Router::authorization_policy`; deny-first/default-deny, SAN/subject principals, header matching; denied calls are `PERMISSION_DENIED` without handler execution. |
| A65 | xDS mTLS creds in bootstrap | planned | With xDS bootstrap. |
| A69 | CRL enhancements | partial | Fail-closed CRL checking on pinned-CA constructors (`mtls_with_crl`, `ca_with_crl`, `ca_mtls_with_crl`): full-chain status required, unknown status and expired CRLs reject; fixtures cross-checked with `openssl verify -crl_check` (GF-06, in-`tls.rs` tests). The provider abstraction and asynchronous directory refresh remain open. [Native TLS APIs](../pbrs-grpc/src/tls.rs) · [A69 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A69-crl-enhancements.md) |
| A82 | xDS system root certs | planned | With xDS bootstrap. |
| A83 | xDS GCP authn filter | boundary | GCP-only; not in the portable kernel. |
| A87 | mTLS SPIFFE support | partial | Exact-match SPIFFE ID constraint on the leaf URI SAN, checked after WebPKI verification (`mtls_spiffe`, `ca_spiffe`, `ca_mtls_spiffe`); can only reject more, never a skip-verify path (GF-06, in-`tls.rs` tests). Selecting a trust bundle by SPIFFE trust domain and receiving the xDS configuration remain open. [Native TLS APIs](../pbrs-grpc/src/tls.rs) · [A87 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A87-mtls-spiffe-support.md) |
| A97 | xDS JWT call creds | planned | JWT call credentials (also usable without xDS). |
| A107 | TLS private-key offloading | boundary | Requires HSM/key-provider integration; not portable. |
| A120 | Post-quantum cryptography | boundary | Pinned `rustls-graviola` 0.2.1 negotiates classical KX only (X25519/P-256/P-384); tracked in code by `post_quantum_key_exchange_available` with a provider-change tripwire test. Re-evaluate at `rustls-graviola` 0.4 (`X25519MLKEM768`, needs rustc 1.89 > MSRV 1.85). |
| ALTS | (no single gRFC; L126/L18x touch it) | boundary | Google-internal transport; JWT/mTLS cover portable auth. |

## Fault tolerance and traffic policy

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A31 | xDS timeout support and config selector | planned | With the xDS client. |
| A32 | xDS circuit breaking | planned | Cluster circuit breakers in the xDS balancer. |
| A33 | Fault injection | planned | Delay/abort injection as an opt-in filter. |
| A48 | xDS least-request LB | partial | `lb/least_request.rs` (CH-07): choice_count sampling (parse: reject <2, clamp >10), least in-flight wins (first sampled breaks ties); RAII guards count unary attempts (abort-safe); streams untracked pending completion plumbing. `least_request_experimental` alias normalized at parse. xDS policy delivery and counting streaming calls through completion remain open. [Least-request policy](../pbrs-grpc/src/lb/least_request.rs) · [A48 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A48-xds-least-request-lb-policy.md) |
| A50 | xDS outlier detection | partial | `lb/outlier.rs` (CH-08): success-rate (mean−stdev·factor) + failure-percentage detectors over per-address call outcomes, ejection cap (floor, resolver-order trim), `base × total_ejections` backoff capped at `maxEjectionTime` (default max(300s, base)), lazy sweep/unejection on picks and observations, `try_lock` call reporting (never blocks; Cancelled dropped); dial failures feed only child backoff. Unary + hedged attempts report via `ingest_call_status` (streaming pending, same coverage as per-call ORCA). E2E: `tests/lb_priority.rs` (eject/uneject a failing backend); detectors pinned by fake-clock unit tests. Streaming terminal outcomes and xDS delivery remain open. [Policy controls](../pbrs-grpc/tests/lb_priority.rs) · [A50 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A50-xds-outlier-detection.md) |
| A52 | xDS custom LB policies | planned | Plugin registry for LB policies. |
| A53 | xDS ignore resource deletion | planned | With the xDS client. |
| A54 | Restrict control-plane status codes | planned | With the xDS client. |
| A55/A60 | xDS stateful session affinity | planned | With the xDS client. |
| A57 | xDS client failure-mode behavior | planned | With the xDS client. |
| A63 | xDS string matcher in header matching | planned | With xDS route matching. |
| A64/A85 | LRS custom metrics | planned | With xDS load reporting. |
| A71 | xDS fallback | planned | With the xDS client. |
| A74 | xDS config tears | planned | With the xDS client. |
| A75 | xDS aggregate-cluster behavior fixes | planned | With xDS clusters. |
| A81 | xDS authority rewriting | planned | With the xDS client. |
| A88 | xDS data error handling | planned | With the xDS client. |
| A89 | Backend service metric label | planned | With ORCA/LRS. |
| A91 | Outlier-detection metrics | partial | `OutlierMetrics` hooks (CH-08): per-method enforced + unenforced (enforcement-roll / cap-overflow) counters, cumulative and never pruned; OTel export (names, units, target labels) lands with the OTel metrics lane. The named OpenTelemetry instruments with target, method and unenforced-reason labels remain open. [OTel exports](../pbrs-grpc/src/otel/mod.rs) · [A91 proposal](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A91-outlier-detection-metrics.md) |
| A95 | xDS endpoint fallback | planned | With the xDS client. |

## xDS control plane

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A27 | xDS global load balancing | planned | Bootstrap + ADS + EDS in the xDS client. |
| A28 | xDS traffic splitting and routing | planned | LDS/RDS route table in the xDS client. |
| A30 | xDS v3 | planned | v3 API surface for the resources above. |
| A36 | xDS for servers | planned | Server-side xDS listener/filter-chain matching. |
| A37 | xDS aggregate and logical-DNS clusters | planned | With xDS clusters. |
| A39 | xDS HTTP filters | planned | Filter chain: RBAC, fault injection. |
| A46 | xDS NACK semantics improvement | planned | With the ADS client. |
| A47 | xDS federation | planned | With the xDS client. |
| A93 | xDS external processing (`ext_proc`) filter | planned | With xDS HTTP filters (A39/A103; `A93-xds-ext-proc.md`). |
| A102 | xDS gRPC service | planned | With the xDS client. |
| A103 | xDS composite filter | planned | With xDS HTTP filters. |
| A110 | Child-channel plugins | planned | With the LB plugin registry. |

## Load reporting

| gRFC | Title | Status | Notes |
|---|---|---|---|
| A51 | Custom backend metrics (ORCA) | shipped | `orca/` (CH-06): vendored v3 protos, `OrcaRecorder` (server/request + merge precedence), `OrcaResponseHook` per-call trailers on all reply shapes, builtin `OpenRcaService` (immediate snapshot + clamped interval + cost filtering), client decode + OOB pump. Wire-proven both directions against pinned grpc-go (byte-identical golden). One pump per address owned by WRR; cross-policy OOB subscription sharing arrives with xDS. |

## Out of scope by category

- `L*` proposals change another language's API or platform support; they do
  not apply to this Rust implementation.
- `P*` proposals change gRPC project process, not implementation behavior.
- A5/A26 (grpclb), A83 (GCP authn filter), A107 (key offloading), A120 (PQC),
  ALTS, and G2 (HTTP/3) are recorded above as explicit boundaries with reasons.

## Evidence

Rows move to **shipped** only with committed behavior tests and, where a peer
exists, cross-implementation evidence. The [task cards](plan/tasks.json)
(FL/EX/OB lanes) carry the per-feature acceptance criteria.
