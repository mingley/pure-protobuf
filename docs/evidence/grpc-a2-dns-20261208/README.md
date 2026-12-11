# DNS service config selection in pbrs-grpc and official gRPC-Go

[Startup recovery](#startup-recovery) · [Limits on a waiting request](#limits-on-a-waiting-request) · [Native client results](#native-client) · [A21/A24 policy validation](#dns-load-balancing-policy-validation) · [Live routing after a DNS change](#native-load-balancer-refresh)

The repository's pinned gRPC-Go client selected an A2 service config from a real DNS TXT response and routed unary health calls to two loopback servers. This packet covers 21 initial selections and seven channel scenarios. Each full replay observed 32 resolver updates and completed 203 RPCs, including the two expected `UNAVAILABLE` responses. [Peer source at dd51b1c](https://github.com/grpc/grpc-go/tree/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef) · [DNS inputs and expectations](cases.jsonl) · [Captured results](results.jsonl)

## Which backends received calls?

| TXT choice or service config | Calls to 127.0.0.1 | Calls to 127.0.0.2 |
| --- | ---: | ---: |
| First choice selects modern `round_robin` | 16 | 16 |
| Language excludes first choice, next selects `pick_first` | 32 | 0 |
| Modern `round_robin` split across two strings of one TXT record | 17 | 15 |
| Legacy `loadBalancingPolicy: "round_robin"` alone | 16 | 16 |
| Legacy `loadBalancingPolicy: "ROUND_ROBIN"` alone | 32 | 0 |
| Legacy `round_robin` and modern `loadBalancingConfig` selecting `pick_first` | 32 | 0 |

The `selected_json` field records the actual string passed to the channel's parser. `rpc_backend_counts` records the peer address of each successful call. For uppercase legacy `ROUND_ROBIN`, the parser received that exact spelling. Under this pin's default case-sensitive balancer registry, lookup falls back to pick-first. The modern list takes precedence when both fields are present. During a repeat, the round-robin cases still reached both servers. The initial split varies as connections become ready. [Go service-config parsing](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/service_config.go#L174-L212) · [Balancer lookup](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/balancer/balancer.go#L84-L96) · [A24](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A24-lb-policy-config.md)

The resolver honored the first eligible choice, exact hostname matching, and the 0% and 100% boundaries. Go matched `GO`, skipped `go` and an empty language list, and accepted an unknown choice field and 101%. A2 specifies case-insensitive languages, empty selectors matching all clients, and rejection of unknown choice fields or out-of-range percentages. A bare service config and a response with an unrelated TXT record before the config produced no parser call at this pin. [A2 wire and selector rules](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A2-service-configs-in-dns.md) · [Go TXT processing](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/internal/resolver/dns/dns_resolver.go#L293-L319) · [Go choice matching](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/internal/resolver/dns/dns_resolver.go#L419-L468)

## Initial resolution and refresh

Each channel scenario supplies a default configuration. Its method-level `waitForReady` is false. The DNS configuration sets that field to true. The fixture reads the active marker through `ClientConn.GetMethodConfig` after the resolver update and checks the outcome of a health RPC.

| Incoming state | Config observed through the client | RPC |
| --- | --- | --- |
| Initial absent TXT | Channel default | OK |
| Initial list with no eligible choice | Unset | UNAVAILABLE |
| Initial malformed JSON | Unset | UNAVAILABLE |
| Good followed by malformed JSON | Previous DNS config | OK |
| Good followed by no eligible choice | Previous DNS config | OK |
| Good followed by absent TXT | Previous DNS config | OK |
| Good followed by selected empty object | Empty config | OK |

A21 requires a channel default or empty config when no service config is chosen. Invalid initial data and invalid updates after a previous success are separate cases. The captured no-choice behavior documents a difference in this Go pin. [A21 error handling](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md#behavior-on-receiving-a-new-grpc-config) · [Go channel update path](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/clientconn.go#L794-L863)

## Replay

Run from the repository root on a host that can bind UDP and TCP on IPv4 loopback, including 127.0.0.2. The recorded host ran Linux x86_64 and Go 1.27.4. The first run needs module downloads. The peer versions and checksums live beside the fixture. [Go module](go.mod) · [Checksums](go.sum) · [Fixture](peer.go)

```sh
cd docs/evidence/grpc-a2-dns-20261208
out=$(mktemp -d)
GRPC_ENABLE_TXT_SERVICE_CONFIG=true GODEBUG=netdns=go \
  GRPC_GO_EXPERIMENTAL_CASE_SENSITIVE_BALANCER_REGISTRIES=true \
  go run -mod=readonly -buildvcs=false . < cases.jsonl > "$out/results.jsonl"
wc -l "$out/results.jsonl"
```

A successful replay writes 28 JSON lines. The program checks the expected policy or channel state, two resolved addresses, and the required number of distinct backends for each routing case. In the input, each outer `txt` array element is one resource record and each inner string is one character string of that record. `@HOST@` denotes the local hostname. The packet exercises the Go peer on plaintext loopback with deterministic selectors and bounded calls. Statistical rollout distribution, DNS deployment behavior and performance have separate test requirements.


## Native client

On [a72eaf8](https://github.com/mingley/pure-protobuf/tree/a72eaf8f5d90b5f5078140e89a746b632bc25946), substituting the A2 TXT value into the existing round-robin socket test caused `Channel::connect_uri` to return `InvalidArgument`. All three new A2 tests failed on that source. After [4cd2191](https://github.com/mingley/pure-protobuf/commit/4cd21912652b2ef46f9eaa5dcf8b33ca299cc07b), those tests passed. A fourth test found that the old field in A2's published example still sent successive calls to the same backend. [fcc4d0a](https://github.com/mingley/pure-protobuf/commit/fcc4d0a18e78ab3ff10f96d492d1240e8610b764) fixed that policy selection.

| Input or transition | Native observation |
| --- | --- |
| Unrelated TXT records surround an ordered choice with `RuSt` and 100% | The channel kept its original authority. Four real RPCs returned A, B, A, B. |
| Legacy `round_robin` or `ROUND_ROBIN` with no modern list | Successive RPCs alternated. With modern `pick_first` also present they stayed on the same backend. |
| No eligible initial choice | Real calls succeeded on the default picker. A separately applied bare JSON config enforced its request-size cap. |
| Invalid first choice envelope | The eager constructor returned `InvalidArgument`. |
| Valid 16-byte request limit, then malformed choice | A successful RPC reached the replacement address. The large request still received `RESOURCE_EXHAUSTED`. |
| Then no eligible choice, followed by a valid limit | The same large request succeeded and was rejected again after the next valid selection. |
| An unrelated TXT attribute changes | The selected document and resolver generation stayed stable. A later selected method config advanced the generation. |
| Two character-strings inside one RR alongside another RR | The loopback UDP reader kept the records separate. Choice selection extracted the inner config. |

The local Rust 1.100.0 run on Linux x86_64 passed 919 library, 40 resolver and 35 service-config tests. The library suite retained its pre-existing ignored HPACK test. The default native library also compiled with Rust 1.85.0. These are functional observations. [Public resolver tests](../../../pbrs-grpc/tests/resolver.rs) · [DNS choice tests](../../../pbrs-grpc/src/resolver/choices.rs) · [UDP reader](../../../pbrs-grpc/src/resolver/txt.rs)

```sh
cargo test --locked -p pbrs-grpc --lib --test resolver --test service_config
cargo +1.85.0 check --locked -p pbrs-grpc --lib
```

## DNS load-balancing policy validation

On December 9, the same ordered policy lists went through native `Channel::connect_uri` with an injected TXT provider and through grpc-go's DNS resolver on loopback. The native client made Greeter calls and the Go client made health calls. Native used a 16-byte request limit to observe the last valid method config. Go used the public `GetMethodConfig` value for `waitForReady`. [Native regressions](../../../pbrs-grpc/tests/resolver.rs) · [Go inputs](lb-validation.jsonl) · [Go results at dd51b1c](lb-validation-result.jsonl)

| Selected DNS service config | Native | grpc-go |
| --- | --- | --- |
| Only unknown policies at startup | Eager constructor returned `InvalidArgument` | Resolver reported an error. First RPC returned `Unavailable`. |
| Working method config, then only unknown policies | On [29a6072](https://github.com/mingley/pure-protobuf/commit/29a6072fa1950ef303cd2e78a34db34be00db009), the oversized call reached the replacement backend. At [ecb5c49](https://github.com/mingley/pure-protobuf/commit/ecb5c49cfebf174a26375b30f1db5601b817b4a1), the small call reached B and the oversized call received `ResourceExhausted`. | Resolver reported an error. The previous method marker stayed active and the RPC succeeded. |
| Unknown, then `round_robin`, then valid `pick_first` | Four RPCs alternated between A and B. | 16 of 32 RPCs reached each backend. |
| Same list, but the unused `pick_first.shuffleAddressList` is the string `"wrong"` | At `0556791` the constructor returned `InvalidArgument`. At [ad8b3b2](https://github.com/mingley/pure-protobuf/commit/ad8b3b2ce1d65420ebf2991dcbc81ff83194bbc0), four RPCs alternated between the two backends. | 16 of 32 RPCs reached each backend. |
| Invalid `pick_first` first, valid `round_robin` second | Eager constructor returned `InvalidArgument`. | Resolver reported an error and the first RPC returned `Unavailable`. |

A24 ends selection at the first supported policy. An invalid option in that policy invalidates the document. A21 preserves the previous method config on a rejected refresh. Native also keeps the other valid alternatives in order for callers of `Channel::service_config_doc`. Direct `ServiceConfig::parse` and `parse_value` validate the entire document. [A24 selection](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A24-lb-policy-config.md) · [A21 update handling](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md#behavior-on-receiving-a-new-grpc-config)

On December 10, both peers accepted this sequence on an existing channel: an unknown name, valid `pick_first`, then a second `pick_first` with the invalid option. The native test observed the newly active 16-byte cap through a real RPC to backend B. On `0556791` that update timed out waiting for the cap to apply. Go observed `waitForReady` change from false to true. When invalid `pick_first` was placed first and requested false again, Go retained true. All three health calls succeeded. The native control likewise retained its limit on an invalid-first refresh and still adopted the new address. [Single-channel Go inputs](lb-validation-refresh.jsonl) · [Observed method config and RPC results](lb-validation-refresh-result.jsonl)

Entry shape has separate compatibility behavior. Native requires every entry to be a single-policy object. In a trailing position the Go pin accepted an empty object, a multi-key object and `null`. Both rejected a trailing string. Validation of nested wrapper policies and switching the active picker are separate from CH-03d. [Go envelope cases](lb-envelope-shapes.jsonl) · [Go results](lb-envelope-shapes-result.jsonl) · [Native parser controls](../../../pbrs-grpc/src/service_config.rs)

Run these native tests from the repository root. The [Go replay](#replay) accepts each linked JSONL input independently.

```sh
cargo test --locked -p pbrs-grpc --test resolver -- --exact \
  a21_dns_unsupported_lb_refresh_preserves_the_effective_policy \
  a2_dns_legacy_policy_and_modern_precedence_route_real_calls \
  a24_dns_refresh_validates_only_the_first_supported_policy
```

### Selected `pick_first` payloads

At [`b66cb68`](https://github.com/mingley/pure-protobuf/commit/b66cb6814b67952dbf502dbcca43d894b57f76d4), `Channel::connect_uri` accepted `{"pick_first":"wrong"}` at startup. On a live refresh, an oversized Greeter request reached the replacement backend despite the previous 16-byte limit. After the fix, startup returns `InvalidArgument`, a small request still reaches the replacement backend, and the oversized request returns `ResourceExhausted`. A later `{"pick_first":null}` can apply a new method limit. [Rust regression tests](../../../pbrs-grpc/tests/resolver.rs)

The pinned grpc-go client processed the same payload shapes over loopback DNS. The first health call returned `Unavailable` for a selected string. On live updates, a string, array, boolean, or number produced a resolver error and the last valid `waitForReady` setting remained active. Both `{}` and `null` applied the replacement method setting. With valid `round_robin` first and the invalid string second, each backend handled 16 of the 32 calls. Two replays produced the same results. [Go inputs](pick-first-shapes.jsonl) · [Captured results](pick-first-shapes-result.jsonl) · [Official parser](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/balancer/pickfirst/pickfirst.go#L96-L102)

Run the Rust cases from the repository root. For Go, use the [peer replay command](#replay) with `pick-first-shapes.jsonl` as its input.

```sh
cargo test --locked -p pbrs-grpc --lib pick_first_payload_shape
cargo test --locked -p pbrs-grpc --test resolver -- --exact \
  a2_dns_legacy_policy_and_modern_precedence_route_real_calls \
  a24_dns_rejects_string_pick_first_on_refresh
```

## Native load balancer refresh

At [`a743e2b`](https://github.com/mingley/pure-protobuf/commit/a743e2bf058a4799d86eee127442b1d6f9655111),
new RPCs follow the updated DNS policy on the **same channel**. Earlier
versions exposed `round_robin` through `Channel::service_config_doc` while
continuing to send every request to A. The regression test counts actual
destinations. [Picker driver](../../../pbrs-grpc/src/client/pool/resolved.rs) ·
[Native tests](../../../pbrs-grpc/tests/resolver.rs)

Each client received the same two language-neutral TXT values. The native
test injected the DNS answers and called two Greeter servers. The pinned
grpc-go client used loopback DNS and health RPCs. Each made 32 calls per
phase after observing the corresponding update.

| Client | Initial `pick_first`, A / B | Same channel after `round_robin`, A / B |
| --- | ---: | ---: |
| Native, `fcc4d0a` | 32 / 0 | 32 / 0 |
| Native, `065dea4` (December 10) | 32 / 0 | 32 / 0 |
| Native, `9ed0d62` (December 11) | 32 / 0 | 32 / 0 |
| Native, `a743e2b` (December 11) | 32 / 0 | 16 / 16 |
| grpc-go, `dd51b1c` (December 11 replay) | 32 / 0 | 17 / 15 |

Both clients reached one backend before the switch and two afterward.
The exact Go split can vary while connections become ready. The replay
matched the [recorded JSON](lb-refresh-go-result.jsonl) byte for byte.
Use the [peer replay](#replay) with [lb-refresh-go.jsonl](lb-refresh-go.jsonl)
in place of `cases.jsonl`. The following additional checks ran on Rust only.

- Three switches to round robin and back kept a stream open on A. The
  two-call limit rejected a third call until the B stream was cancelled.
  The server-side TCP counts settled at A/B = 2/1 during rotation and 2/0
  after returning to sticky routing. Finishing the original stream left
  1/0 and dropping the channel left 0/0.
- A malformed policy preserved the last valid picker while B joined the
  address list. Changing only the method cap to 16 bytes preserved the
  round-robin cursor and rejected an oversized request.
- A wait-for-ready call initially had no hash source. Adding
  `requestHashHeader` to `ring_hash` let that same call finish once, with
  a single RPC permit and no duplicate server invocation.

Run the integrated tests from the repository root.

```sh
cargo test --locked -p pbrs-grpc --test resolver dns_refresh_
cargo test --locked -p pbrs-grpc --features tonic --test resolver
cargo +1.85.0 test --locked -p pbrs-grpc --test resolver
```

On Linux x86_64 with Rust 1.100.0 and protoc 35.1 the four matching tests
passed five consecutive runs. All 46 resolver tests passed with default
features and with the Tonic bridge enabled. The default build and all 46
resolver tests also passed on Rust 1.85.0. The original [two-backend probe](lb-refresh.rs)
passed separately using the test helpers from `05e1321`. To compare old
and current code in disposable checkouts, run this on each revision.

```sh
git show 05e1321:pbrs-grpc/tests/resolver.rs > pbrs-grpc/tests/ch03b_observation.rs
cat docs/evidence/grpc-a2-dns-20261208/lb-refresh.rs >> pbrs-grpc/tests/ch03b_observation.rs
cargo test --locked -p pbrs-grpc --test ch03b_observation dns_refresh_changes_runtime_balancer -- --exact
```

The connection counts are settled observations for two healthy backends.
Peak socket use under sustained churn, every pair of nested policies,
cross-language streaming transitions, TLS and timing require separate
qualification.

## Startup recovery

On December 11, 2026, native revision [`1c6e37f`](https://github.com/mingley/pure-protobuf/commit/1c6e37ffaebc7cc3e72ce20d2ea5065cef48ad50) and the pinned
[grpc-go peer](https://github.com/grpc/grpc-go/tree/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef)
each received a bad or missing first config followed by a valid round-robin
policy on **the same channel and addresses**. Both ran on Linux x86_64.
The table shows the first RPC outcome. After the update, all six Go
channels returned `OK` with the DNS method marker and all six native
channels reached both loopback servers.

| First TXT answer | Caller default | Native with [recovery enabled](../../resolver-contract.md#recovering-from-an-invalid-first-dns-config) | grpc-go at `dd51b1c` |
| --- | --- | --- | --- |
| Malformed JSON | None | `Unavailable` | `Unavailable` |
| Malformed JSON | Supplied | OK, caller default | `Unavailable` |
| No eligible choice (0%) | None | OK, empty settings | `Unavailable` |
| No eligible choice (0%) | Supplied | OK, caller default | `Unavailable` |
| No attribute | None | OK, empty settings | OK, unset marker |
| No attribute | Supplied | OK, caller default | OK, caller default |

The [A21 draft's selection rules](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md#behavior-on-receiving-a-new-grpc-config)
treat no matching choice like absence. Its [channel arguments section](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A21-service-config-error-handling.md#service-config-channel-arguments)
specifically permits a configured default for an invalid first document.
Native follows that exception, including for an explicit empty object.
Without recovery, the existing constructor still rejects invalid input
with `InvalidArgument`.

Native tests injected complete TXT records and sent real Greeter calls.
A 16-byte request limit identified the caller default. A short call
succeeded and an oversized call failed until the DNS policy took over.
The Go fixture used loopback DNS, a `waitForReady` marker and health RPCs.
These are independent observations of config selection. The peer, request
and config marker differ, so no latency or throughput comparison follows.

Additional native checks covered a malformed selected `pick_first`, a
wait-for-ready RPC resuming on A followed by a call to B, deadline expiry,
explicit cancellation and drop with one admission permit, and refresh
shutdown on final drop. After a malformed first response, an absent answer
moved Channelz from `TRANSIENT_FAILURE` to `IDLE`. The first RPC moved it
to `READY`. A selected `{}` overrode the caller limit and removing TXT
restored it. An invalid refresh kept a working round-robin policy even
when the caller default requested sticky routing and a new address appeared.

### Reproduce startup recovery

Run from the repository root. The default feature set supports Rust 1.85.0.
The optional Tonic tests used Rust 1.100.0. Both used protoc 35.1.

```sh
cargo test --locked -p pbrs-grpc --test resolver dns_startup_
cargo test --locked -p pbrs-grpc --test resolver --test service_config --test channelz
cargo test --locked -p pbrs-grpc --features tonic --test resolver --test tower_client
cargo +1.85.0 test --locked -p pbrs-grpc --test resolver
```

Replay the [six two-step inputs](startup-recovery.jsonl) with Go 1.27.4
and the pinned module in this directory. Two runs produced identical
[results](startup-recovery-go-result.jsonl).

```sh
cd docs/evidence/grpc-a2-dns-20261208
out=$(mktemp)
GRPC_ENABLE_TXT_SERVICE_CONFIG=true GODEBUG=netdns=go \
  GRPC_GO_EXPERIMENTAL_CASE_SENSITIVE_BALANCER_REGISTRIES=true \
  go run -mod=readonly -buildvcs=false . < startup-recovery.jsonl > "$out"
cmp startup-recovery-go-result.jsonl "$out"
```

This checks unary recovery on loopback. It leaves startup during TLS
handshakes, streaming setup and system TXT transport failures for further
qualification.

### Limits on a waiting request

**A new DNS request limit applies to new unary calls.** If a 28-byte call
is already waiting for a connection when a 16-byte limit arrives, both
clients send the waiting call. Both reject a fresh copy before the server
handler runs. Set a [local channel limit](../../resolver-contract.md#recovering-from-an-invalid-first-dns-config)
to enforce a maximum from the first request.

We tested two ways a wait-for-ready call can start on Linux x86_64 at
[`586b98d`](https://github.com/mingley/pure-protobuf/commit/586b98d9b8422d0f86539f35c5c318f96bc8fb6f).
Each row uses the same channel and addresses before and after the DNS update.

| Initial condition | Rust with recovery enabled | grpc-go `dd51b1c` | Handler calls before a fresh RPC, Rust / Go |
| --- | --- | --- | --- |
| Malformed initial document | Waited through recovery, then OK | `Unavailable` before DNS changed | 1 / 0 |
| Valid `pick_first`, connection delayed | Waited, then OK | Waited, then OK | 1 / 1 |

With malformed DNS, the Go client finished even with `WaitForReady(true)`.
The [failing picker](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/clientconn.go#L872-L894)
returns a [terminal status](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/picker_wrapper.go#L157-L176).
With a local 16-byte limit during this failure, native returned
`ResourceExhausted` and Go still returned `Unavailable`. Neither local-limit
control reached a handler. This case distinguishes startup behavior.
Only the second row compares two calls pending at the time of the update.

In that second row the [native test](../../../pbrs-grpc/tests/resolver.rs)
withheld the listener and observed the pending call holding the only RPC
permit. The [Go test](startup_limit_test.go) withheld the dial, observed
`stats.Begin`, and required `stats.DelayedPickComplete`. Both waited for the
client to report the new limit before allowing a connection. Native reads
[wire limits at call creation](https://github.com/mingley/pure-protobuf/blob/586b98d9b8422d0f86539f35c5c318f96bc8fb6f/pbrs-grpc/src/client/unary.rs#L597-L602).
Go combines [method and caller limits](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L405-L418)
before [the attempt begins](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L550-L567).

After the pending call, a fresh 28-byte request failed with
`ResourceExhausted` and a small one succeeded. Removing the DNS cap
and setting only a local 16-byte limit rejected the large request.
Removing both admitted it again. Both handlers finished with exactly
three invocations in the delayed-connection case. Rust used Greeter
and injected TXT answers. Go used health RPCs and loopback DNS. The
clients exchanged the same size request with their own servers.
These checks cover unary request limits only. Streaming, TLS and retry
timing require separate controls.

#### Replay the limit comparison

The delayed-connection result repeated five times on Rust 1.100.0 and
Go 1.27.4. The native filter also exercises the original deadline,
explicit cancellation, drop and release of a single admission permit.
All 52 resolver tests passed on Rust 1.85.0 and 1.100.0 with default
features and on 1.100.0 with the Tonic bridge.

```sh
cargo test --locked -p pbrs-grpc --test resolver dns_startup_
cd docs/evidence/grpc-a2-dns-20261208
GRPC_ENABLE_TXT_SERVICE_CONFIG=true GODEBUG=netdns=go \
  GRPC_GO_EXPERIMENTAL_CASE_SENSITIVE_BALANCER_REGISTRIES=true \
  go test -mod=readonly -buildvcs=false -run '^TestDNSRequestLimit$' -count=5 -v .
```

For the native malformed-startup row, run the [original probe](startup-pending-limit.rs)
in a disposable checkout from the repository root. Three replays printed
`local=ResourceExhausted waiting=Ok fresh=ResourceExhausted backend_calls=1`.

```sh
git show 1c6e37f:pbrs-grpc/tests/resolver.rs > pbrs-grpc/tests/ch03c_observation.rs
cat docs/evidence/grpc-a2-dns-20261208/startup-pending-limit.rs >> pbrs-grpc/tests/ch03c_observation.rs
cargo test --locked -p pbrs-grpc --test ch03c_observation observe_waiting_request_at_first_valid_cap -- --exact --nocapture
```
