# Implementation status

The [v0.2.4 release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.4)
published `pbrs 0.2.4`, `pbrs-grpc 0.1.3` and `protobuf-tonic 0.1.3` from
`065dea4` on December 10, 2026.
[Published archives](release-readiness.md#published-versions) · [Release notes](../CHANGELOG.md#release-0-2-4)
· [Unreleased changes](../CHANGELOG.md#unreleased)

`pbrs` provides Protocol Buffers messages, code generation, reflection,
ProtoJSON (including `FieldMask` and `Any`), and text format. `pbrs-grpc`
provides the native HTTP/2 gRPC client and server; `protobuf-tonic` integrates
`pbrs` messages with tonic 0.14+. Start with the [documentation index](README.md) for
working examples and task guides.

## Current source and release-rehearsal records

- The earlier full December 7 rehearsal passed all 16 jobs. The three locally exercised
  archives match GitHub's build provenance for `9b3b337`. The changelog
  tracks subsequent experimental kernel fixes separately.
  [Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/47838504760) ·
  [Later changes](../CHANGELOG.md#post-candidate)
- The December 4 publisher passed all 14 CI gates on the signed tag. Registry
  readback matched all three GitHub archives, and all five release assets passed
  build-provenance verification. [Publisher](https://github.com/mingley/pure-protobuf/actions/runs/47236943033) ·
  [Registry digests](release-readiness.md#published-versions)
- The December 3 Release rehearsal passed all 14 CI gates and packaged
  `pbrs 0.2.3`, `pbrs-grpc 0.1.2`, and `protobuf-tonic 0.1.2` from
  `f1677ea`. The independent local archives matched all three attested
  SHA-256 values. [Rehearsal digests](release-readiness.md#december-3-rehearsal) ·
  [Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/47180796474)

- At [`65b81bf8`](https://github.com/mingley/pure-protobuf/commit/65b81bf818f6437196bbe28bd2d8eb56139f43b8),
  all 14 [CI jobs](https://github.com/mingley/pure-protobuf/actions/runs/44618528084),
  five enabled [compatibility jobs](https://github.com/mingley/pure-protobuf/actions/runs/44618528070),
  the [parity audit](https://github.com/mingley/pure-protobuf/actions/runs/44618527988),
  all seven [Miri kernel jobs](https://github.com/mingley/pure-protobuf/actions/runs/44618528026),
  and the [release rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/44628944680)
  passed (see the [release checklist](release-readiness.md#candidate-versions)).
  The final release commit/tag still re-verifies exact-SHA CI.
- At [`d02cf609`](https://github.com/mingley/pure-protobuf/commit/d02cf609ac1b0ccd142fad7790b1d6bc2416936c),
  all 14 [CI jobs](https://github.com/mingley/pure-protobuf/actions/runs/42873027919),
  five enabled [compatibility jobs](https://github.com/mingley/pure-protobuf/actions/runs/42873027747),
  and the [parity audit](https://github.com/mingley/pure-protobuf/actions/runs/42873027995)
  passed; its [hosted dry run](https://github.com/mingley/pure-protobuf/actions/runs/42882110957)
  and [independent readback](https://github.com/mingley/pure-protobuf/actions/runs/42882645797)
  verified all three packaged crates, the CycloneDX SBOM, and five provenance
  attestations (see the [release checklist](release-readiness.md#candidate-versions)).
  Optional Miri/sanitizer and fuzz jobs were skipped; the parity audit includes
  known gaps, and later commits require their own exact-SHA CI.
- At [`9acfc0b6`](https://github.com/mingley/pure-protobuf/commit/9acfc0b6ceb8e8857109ff487402aa6512202618),
  all 14 [CI jobs](https://github.com/mingley/pure-protobuf/actions/runs/42810163563)
  (including the required `i686` plaintext and caller-configured mTLS cells on
  Rust 1.85 and stable), five [compatibility jobs](https://github.com/mingley/pure-protobuf/actions/runs/42810163478),
  the [parity audit](https://github.com/mingley/pure-protobuf/actions/runs/42810163526),
  and its [release dry run](https://github.com/mingley/pure-protobuf/actions/runs/42817437789) /
  [readback](https://github.com/mingley/pure-protobuf/actions/runs/42863449492) passed.
- All six [Miri lanes](https://github.com/mingley/pure-protobuf/actions/runs/42797917914)
  passed at `cab0e580` (and earlier at
  [`f73b85d`](https://github.com/mingley/pure-protobuf/actions/runs/42783426107) and
  `0685d7f6`), alongside [streaming ownership checks](https://github.com/mingley/pure-protobuf/actions/runs/42782758596)
  and [`10d94697` Miri](https://github.com/mingley/pure-protobuf/actions/runs/42200175953)
  (which includes interpreted `i686` checks for the `alloc-only` publication cell).
- Earlier CI, compatibility, parity, and dry-run provenance records remain
  retained for [`5ff80d57`](https://github.com/mingley/pure-protobuf/actions/runs/42794817426)
  ([readback](https://github.com/mingley/pure-protobuf/actions/runs/42795147276),
  [attestation](https://github.com/mingley/pure-protobuf/attestations/65745378)),
  [`5fe70efd`](https://github.com/mingley/pure-protobuf/actions/runs/42773096505)
  ([readback](https://github.com/mingley/pure-protobuf/actions/runs/42773426845)),
  [`1e6174f2`](https://github.com/mingley/pure-protobuf/actions/runs/42726308637),
  [713038c7](https://github.com/mingley/pure-protobuf/actions/runs/42741860995),
  [001d0b8b](https://github.com/mingley/pure-protobuf/actions/runs/42718098243),
  [4037304c](https://github.com/mingley/pure-protobuf/actions/runs/42705533856),
  [4a2d8e26](https://github.com/mingley/pure-protobuf/actions/runs/42694074846),
  [6024ac88](https://github.com/mingley/pure-protobuf/actions/runs/42682463666),
  [1472791](https://github.com/mingley/pure-protobuf/actions/runs/42530248925),
  and [10d94697](https://github.com/mingley/pure-protobuf/actions/runs/42205359709),
  plus the [11683-to-f73 shared-host dev-loop audit](https://github.com/mingley/pure-protobuf/actions/runs/42792051248).

Built-in native TLS (`rustls-graviola` 0.2.1) is selected on `x86_64` and
`aarch64`. On other architectures (including `i686-unknown-linux-gnu`, where an
earlier unconditional `graviola` dependency failed at
[`f73b85d`](https://github.com/mingley/pure-protobuf/actions/runs/42787512926)),
built-in TLS constructors return `UNIMPLEMENTED` after preliminary checks, and
applications can supply a trusted rustls configuration through
`ClientTls::from_rustls` / `ServerTls::from_rustls`.

## Storage, codegen, and runtime profiles

- **Runtime/build feature split**: `pbrs` `default-features = false` omits
  `codegen`, `conformance`, `reflect`, `json`, and `text` so binary-only
  runtime consumers compile only the wire kernel; format/reflection features
  can be re-enabled selectively.
- **Message layouts**: choose the default lazy layout for sparse reads and
  unchanged forwarding, [owned nested messages](guides/codegen.md#owned-nested-message-fields)
  for full traversal, or [`boxed(path)`](guides/codegen.md#box-selected-nested-fields)
  for selected singular children. Opt-in
  [`safe_message_defaults(true)`](guides/codegen.md#safe-generated-defaults)
  supports `#![forbid(unsafe_code)]` in generated bindings while runtime
  dependencies retain their own scoped unsafe blocks.
- **Bytes, ordered maps, and namespace hygiene**:
  [`Config::bytes(paths)`](guides/bytes.md) selects shared `ProtoBytes` storage
  with owned shared getters; [ordered maps](guides/maps.md)
  (`Config::btree_map(paths)`) use key-sorted `TreeMap` storage; nested-map
  ProtoJSON and `FieldMask` JSON are supported;
  [namespace controls](../tests/proof/namespace_symbols/README.md) and
  [field-view collision handling](../tests/proof/field_views/README.md) keep
  colliding schema names (`Default`, `Some`, `Send`, `Arc`, `SELF`, `pbrs`,
  `std`, `core`) valid Rust; map removal preserves unrelated duplicate-key
  winners ([cost record](evidence/map-removal-20261106/README.md)).
- **Explicit `alloc-only` profile**: [Cortex native/Prost bindings](guides/alloc-only.md)
  compile for `thumbv7em-none-eabi` with host `std` codegen kept separate.
  Reflection, JSON/text, transports, and the `rust_out` ABI stay `std`-only,
  and `std` wins if unified.
- **Endpoint origins and balanced channels**: direct endpoints support logical
  URI origins independently of dialing and TLS
  ([transport guide](guides/transport-controls.md#request-origin-and-dial-target)),
  and static/watched balanced channels preserve per-endpoint executors and full
  URI authorities ([executor notes](guides/transport-controls.md#connection-executors)).
  See the [benchmark results](benchmarks.md), [parity summary](parity.md), and
  [API comparison](guides/comparison.md) for measured gains, remaining losses,
  and boundaries.

Sustained production qualification remains open; use the
[release checklist](release-readiness.md) to track release evidence, the
[release policy](RELEASE.md) for publishing gates, and the
[work queue](../TODO.md) for active tasks.

The [November 5 status history](evidence/status-history-20261105.md) preserves
earlier checks and measurements with their original source revisions. The
capability sections below describe implementation scope. These checks are
not a production certification.

## Recovery classification

Older notes mixed implemented features, experiments and qualification gaps.
Read their status as follows:

| Classification | Meaning |
|---|---|
| **Implemented** | Source capabilities below, subject to their documented limits. Implementation is not production qualification. |
| **Unfinished** | Full Edition 2024/typed-extension coverage, generated borrowed views, a complete official upb-compatible kernel, xDS, full telemetry and sustained production/performance qualification. The [queue](../TODO.md) tracks concrete work. |
| **Archived experiments** | [Closed inventory](inventory/README.md). The `#39` flatten and `#57` heap-copy drafts were not accepted as wins; later related implementations have independent evidence. Do not resurrect a closed diff from an old result. |
| **Missing evidence** | Recorded CI, conformance, and interop numbers are historical results, not GR-03+ qualification. macOS source-bind is in the required `macos` job; that does not qualify GR-03+. |

The macOS `127.0.0.2` source-bind failure (OS error 49 /
`AddrNotAvailable` at
[fa48d599](https://github.com/mingley/pure-protobuf/commit/fa48d599b3fdd797d53fff98647dea25a601aae3))
is fixed in this slice. TCP tests listen on `127.0.0.1`, dial with the shipped
`connect(..., Some(bind))`, and assert that the accepted peer IP equals the
bound source IP. The tests use `127.0.0.2` when that alias is bindable;
otherwise they use a distinct non-loopback IPv4 that survives the same
listen+accept proof. Bind failure is not treated as success.

## Verified

The entries below are historical results at the revisions they name.

### Workspace and CI

- Final local execution check on `3a7aa128` source plus the documentation and
  evidence updates: `PATH=/opt/homebrew/bin:$PATH CARGO_BUILD_JOBS=2 cargo test
  --locked --workspace --quiet` passed, including documentation and compiled
  consumer recipes. Existing compiler-version and documentation ignores remain;
  none were added to make the run pass. The separate
  [full source CI checkpoint](https://github.com/mingley/pure-protobuf/actions/runs/36622116837)
  was still running when this record was prepared; local success is not its
  completion verdict.
- At audited revision `37683917`, [CI run 36594564013](https://github.com/mingley/pure-protobuf/actions/runs/36594564013)
  passed formatting, Clippy and workspace tests; its final rustdoc step failed.
  See the [audit](audit-2026-09-29.md#correctness-and-ci) for the separate
  compatibility failure and this update's verification scope.
- Routine pushes and PRs use Quick checks. Release qualification runs the full
  matrix, including Clippy, workspace tests, rustdoc, official conformance,
  grpc-interop, MSRV, macOS onboarding, package consumers and generated-output
  drift. [CI budget and release qualification](RELEASE.md#ci-budget-and-release-qualification)
- `msrv-core` uses rustc 1.85 `--lib` for `pbrs` and `pbrs-grpc`.
- `msrv-tonic` uses rustc 1.88 for `protobuf-tonic`.
- The `test` job installs `protobuf-compiler` for codegen tests and guide
  snippet checks. Both adapter builds use checked descriptors.

### Public guide recipes (QG-07)

- Six named recipes in the [operations guide](guides/operations.md) are
  extracted into a fresh consumer with the documented features, compiled,
  and exercised over bounded in-memory HTTP/2. They cover health Check/Watch,
  reflection, rich `ErrorDetails` trailers and the actual `from_io` greeting.
- The [production-service guide](guides/production-service.md) reuses the
  compiled TLS/mTLS demo for admission/stream limits, overload recovery and
  drain. Its fresh-consumer test remains part of onboarding.
- API mutation to a nonexistent method fails compilation; surrounding prose
  changes do not affect the extracted program. Offline links, anchors,
  caveats and negative syntax tests remain checked; prose-equality pins in
  the greeter example were replaced by a shorter error-lifecycle overview.
- Local 2026-09-29 validation: documentation 24 passed; onboarding 15,
  pbrs-build 30 and plugin 44 passed, with three existing compiler-version
  tests ignored; greeter 16 passed and warning-strict rustdoc passed. The
  [task card](plan/world-class/tasks.json) records exact commands. This
  bounded recipe validation does not replace QG-06's sustained soak.

### Protobuf compatibility

- Conformance v35.1 (`--maximum_edition 2023`, `protoc` hidden / vendored
  file descriptor set) passes required x2 binary+JSON and text suites:
  5631 binary+JSON + 909 text, 0 unexpected. `--enforce_recommended` reports
  the same result. There is no skip list.
- The empty file-descriptor-set hole closed in #6. `build.rs` used to write
  `[]` when `protoc` was missing; #6 ships `vendor/google/conformance_fds.bin`
  and falls back to it. That was the 2090 JsonOutput / `missing desc` cluster.
  CI printed the same totals.
- Official `protoc --rust_out` 4.35.1-release (`kernel=upb`) for
  `proto/person.proto` links against this crate as `protobuf` and
  parse -> serialize -> parse roundtrips (`rust_out_person/`).
- `rust_out_shared` targets 19 original `rust/test/shared` consumer crates.
  At `37683917`, `test_map_int32_enum` failed and stopped the runner after the
  first crate. At `c89608bd`, all 19 crates pass (233 original tests), with
  three additional generated-API regressions. The original assertions are
  unchanged. The additional suite exclusions are listed below.
- The separate `3a7aa128` closed-enum follow-up passes the same 233 original
  tests plus six regressions in ordinary execution and Miri; core
  library/native shared/runtime/kernel tests pass 96/38/26/18, with Miri
  covering library/runtime/kernel 96/26/18. Its
  [Linux compatibility run](https://github.com/mingley/pure-protobuf/actions/runs/36622048393)
  and [Linux kernel Miri run](https://github.com/mingley/pure-protobuf/actions/runs/36622048523)
  also passed. This is scoped kernel recovery, not full upb compatibility.
- Fixed-input parser smoke tests coexist with coverage-guided targets in
  `fuzz/`. The [2026-09-28 campaign](evidence/fuzz-2026-09-28.md) ran five
  targets for about five minutes each and found defects that were fixed.
  It does not satisfy the longer qualification campaign.
- The grpc 0.9 unary remap (`grpc_remap/`) reports
  `ok name=ada message=Hello ada` through `protobuf-shim` -> pbrs, not
  protobuf-tonic.
- 38 `google_shared` tests cover a plugin-generated subset of
  `rust/test/shared`.
- Plugin round-trip works, including `./scripts/gen.sh`.
- File, enum, method, message, and field custom options survive
  FileDescriptorSet parse (`custom_option(n)`; file options on
  `FileDescriptor` / `DescriptorPool::get_file`).

### protobuf-tonic

- `protobuf-tonic` on this Tonic 0.14 stack covers all four RPC shapes:
  unary, client-stream, server-stream, and bidirectional streaming. It also
  covers `Status` code+message.
- Initial `Response` metadata is headers. `Status` metadata is HTTP/2 trailers.
  Client-stream, server-stream, and bidirectional streaming carry both with the
  same split as unary.
- Server-stream `Status` trailers also work when the handler returns
  `Ok(Response(stream))` and the stream errors before any item: empty stream
  plus error, or first item `Err`. Headers stay on `Response.metadata`;
  trailers stay on `Status.metadata`.
- Handler `Err(Status)` before opening a stream still lands on the call
  `Result`. Client-stream headers need the reply `Response`.
- `tests/interop.rs` has same-process analogues of official interop names:
  `unimplemented_method`, `unimplemented_service`, `special_status_message`,
  `empty_unary`, `large_unary`, `empty_stream`, `cancel_after_begin`,
  `cancel_after_first_response`, `timeout_on_sleeping_server`, and
  `custom_metadata`.
- `large_unary` sizes (271828 / 314159) are `hello.proto` string fields
  (`name` / `message`), not official `SimpleRequest.payload.body` /
  `response_size`.
- Cancel analogues abort the client future (`JoinError::Cancelled`), not a
  `Status`.
- `timeout_on_sleeping_server` is unary `Request::set_timeout` ->
  `Code::Cancelled` / "Timeout expired", not `DeadlineExceeded`.
- `custom_metadata` on unary `SayHello`: the client sends
  `x-grpc-test-echo-initial` and `x-grpc-test-echo-trailing-bin`; the ASCII
  echo is `Response.metadata` headers. Kernel `pbrs_grpc::Response::trailers()`
  carries OK-path custom trailers, and `Streaming::trailers()` waits for
  end-of-stream. `protobuf-tonic` uses Tonic's `Response`, which has no
  `trailers()`, so `x-grpc-test-echo-trailing-bin` is absent on that adapter's
  OK path.
- This is same-process tonic, not official interop, and not a Google peer.
- Gzip is covered in `tests/gzip.rs`.
- Generated stubs expose `with_interceptor` and
  `max_decoding_message_size` / `max_encoding_message_size`
  (`tests/interceptor_size.rs`).
- The `tonic-bench` codec survey uses `proto/codec_cases.proto` against prost
  and v4/upb. Its [recorded results](benchmarks.md) include wins and losses;
  they are historical diagnostics, not current adapter throughput claims.
  CI runs harness correctness checks separately from performance campaigns.

### Benchmarks and native gRPC

- `./bench` fails the process if a gated case loses encode or owned decode to
  prost, v4, or buffa owned.
- The twelve cases are empty, person, tat_populated, packed_256, map_64,
  nested_8, strings, unpacked_256, packed_fixed_256, packed_fixed64_256,
  packed_float_256, and repeated_nested_8.
- View is gated except `tat_populated`, `person`, and packed-fixed rows.
- `pbrs-grpc` is a native HTTP/2 gRPC kernel over pbrs. It is not tonic.
- Official `grpc.testing.TestService` interop binaries
  (`pbrs-grpc-interop-server` / `pbrs-grpc-interop-client`) pass the shared
  uncompressed `_TEST_CASES` against Go `interop/client` and `interop/server`
  (`--use_tls=false`), plus the four gzip cases kernel-vs-kernel.
- Loopback `rpc-bench` latency is process-gated: kernel median ns must be
  strictly below tonic 0.14 on `empty_unary` and `large_unary`.
- Server-streaming and bidirectional ping-pong throughput are gated at 90% of
  tonic 0.14, within the same noise band. Client-streaming upload is gated at
  90% of tonic 0.14 the same way.
- QPS is reported, not gated, for empty/large at conc=1/conns=1 and
  conc=16/conns=4. Nonzero RPC errors still fail the process.
- `scripts/grpc-server-bench.sh` also reports loopback bidirectional ping-pong
  and client-streaming upload against grpc-go, not the Xeon unary tables.
- `Channel::connect_pool` opens independent h2 driver tasks.
- `Channel`, `GreeterClient` / `TestServiceClient`, and `GreeterServer` /
  `TestServiceServer` expose `max_decoding_message_size` /
  `max_encoding_message_size` with 4 MiB inbound by default and unlimited
  outbound by default.
- Oversize encode or decode is `RESOURCE_EXHAUSTED` on every call shape
  (`pbrs-grpc/tests/message_size.rs`).
- These results are not a latency or QPS win claim. `protobuf-tonic` remains
  the Tonic adapter.
- [SB-21](evidence/sb21-claims-scenarios.md) now exports scheduled-send
  histograms and conserved measurement-window accounting, with randomized
  repeats and frozen scenario execution. Reference aggregate arrival-rate
  normalization/independent accounting and a valid two-harness headroom
  smoke remain open; nominal Go offered load is per outstanding slot.
- [SB-24](evidence/sb24-matrix.md) passes 144 local transport wiring cells,
  not a throughput campaign. Native/native TLS sessions used AES-256;
  native/tonic used AES-128; tonic/tonic is configured for AES-128 but lacks
  actual load-session telemetry. Cipher equality, full peer settings,
  Go/C++ parity and dedicated-host resource/headroom evidence remain open.
  This slice did not change the core cipher-policy API.
- [RX-09](evidence/rx-09.md) retains 48 Callgrind captures comparing the
  pre-change source with `9a04f82b`. Within the native workloads, unary/streaming
  instructions fell 9.33%/8.58% and allocated bytes fell 19.07%/15.93%;
  allocation counts were essentially unchanged. Response bytes/counts and
  codec/handler work must be equalized before any beat-tonic claim.
  [SB-23](evidence/sb23-perf-ci.md) retains real failed-build evidence and
  two successful corrected-parser pairs with 88 cells per revision. SB-23 is
  complete; unavailable instructions are excluded. SB-20 thresholds remain
  advisory until 30 comparable artifact runs exist in a compatible host cohort;
  the retained Intel and AMD pairs cannot be pooled.

## Shipped Capabilities and Boundaries

The native gRPC kernel (`pbrs-grpc`) supports all four call shapes and five
transport backends: TCP/h2c, TLS, mTLS, Unix Domain Sockets, and in-process
`from_io`.

### Transport and Security Invariants

- **Certificate verification**: Built-in `ClientTls::webpki` and `ClientTls::ca` constructors verify the server using WebPKI or a configured CA. `ClientTls::from_rustls` retains the caller's verification policy; callers must provide an authenticating verifier. The wrapper cannot certify an opaque verifier; disabling verification is unsupported. There is no built-in skip-verify constructor.
- **ALPN requirement**: every TLS handshake requires ALPN `h2`.
- **Peer information**: mTLS peer identities are exposed through `Rpc::peer_identity`; Unix caller credentials (`SO_PEERCRED` / `LOCAL_PEERCRED`) are exposed through `Rpc::peer_cred`; incoming requests also carry Tonic-shaped `TcpConnectInfo`, `UdsConnectInfo`, and `TlsConnectInfo` extensions.
- **In-process channels**: `Channel::from_io` provides memory-backed streaming without socket overhead, but does not perform transparent retry or connection pooling.
- **Adapter and browser features**: optional `prost`, `tower`, `tonic`, `tonic-gzip`, `zstd`, `native-roots`, and HTTP/2 `grpc-web` (`application/grpc-web` and `application/grpc-web-text` unary/server-streaming with opt-in CORS) ship behind Cargo features on `pbrs-grpc`; `protobuf-tonic` additionally provides `prost_to_pbrs` and `pbrs_to_prost` wire-conversion helpers.

### Name Resolution, Load Balancing, Retry, and Proxy

- **Direct dialing remains default**: `Channel::connect` and generated `FooClient::connect` dial one `host:port`.
- **Resolver URI channels are opt-in**: `Channel::connect_uri` accepts `dns:`, `passthrough:`, `ipv4:`, `ipv6:`, `unix:`, and `unix-abstract:`. DNS hostnames need explicit `DnsConfig` refresh and retry bounds.
- **Service config adoption.** DNS-managed channels select A2 TXT choices and apply updated method policies. Invalid refreshes retain the last valid policy. Initial routing accepts modern and legacy LB fields. On main, an existing channel can switch between `pick_first` and `round_robin` without moving open streams. Startup recovery from a bad initial document is still open. [Publishing example and scoped results](resolver-contract.md#dns-service-config-choices)
- **Load balancing**: resolver-managed channels default to `pick_first`. `loadBalancingConfig` can select `round_robin`, `weighted_round_robin`, `ring_hash`, `least_request`, `random_subsetting_experimental`, `priority`, or `outlier_detection`. These are source- and test-covered, not production-qualified traffic management.
- **Transparent retry**: Each attempt retries transparently at most once with proof of non-execution and before response commitment; see the [retry contract](retry-contract.md).
- **Service-config retry**: `Channel::service_config` and resolver service config support `retryPolicy` with backoff, throttling, per-attempt receive timeout, pushback, and retry stats. Unary and server-streaming calls retry before response commitment. [Client uploads](service-config.md#retrying-a-small-client-upload) and [bidirectional calls](service-config.md#when-a-bidirectional-call-fails) can retry on a qualifying trailers-only failure with the sender open.
- **Hedging**: Unary `hedgingPolicy` is opt-in and bounded by `maxAttempts`. Ordinary initial response headers commit the hedge race and cancel competing in-flight attempts (`RST_STREAM(CANCEL)`). See the [retry contract](retry-contract.md). Streaming hedging is not supported.
- **HTTP CONNECT proxy**: TCP dials consult `HTTPS_PROXY` / `NO_PROXY` and tunnel with CONNECT, including TLS end-to-end through the tunnel. There is no per-channel proxy option.
- **xDS**: xDS target URIs and the xDS control plane are not implemented.

### Messaging and Protocol Limits

- **Message caps**: inbound messages are capped at 4 MiB by default through `max_decoding_message_size`; oversize frames fail with `Code::ResourceExhausted`.
- **Metadata and trailers**: ASCII metadata and binary `-bin` trailers are supported (with ASCII case-insensitive `-bin` validation on mutations), plus read-only raw wire value accessors (`Metadata::get_raw`, `Metadata::get_all_raw`). OK-path custom trailers are available through `Response::trailers` and `Streaming::trailers`.
- **Rich status.** `Status::rpc()` verifies the code in a packed `google.rpc.Status` before exposing its details. A conflicting code returns `INTERNAL` from the typed accessor. `Status::code()` and `Status::message()` report the outer trailers. [Handling rich errors](guides/operations.md#rich-errors-with-errordetails)
- **Defensive caps**: rapid reset (CVE-2023-44487) defense uses `ServerConfig::max_pending_accept_reset_streams`; CONTINUATION flood prevention uses `max_header_list_size` (16 KiB); connection recycling uses `max_connection_age` (plus or minus 10% jitter).

- **Small-response burst:** On source
  [713038c7](https://github.com/mingley/pure-protobuf/commit/713038c7f2d60da41824531a7b81920183c7510b),
  a [wire test](https://github.com/mingley/pure-protobuf/actions/runs/42735589419)
  using the default client budget parked 103 non-final, 9-byte response DATA
  frames; the 104th caused `ENHANCE_YOUR_CALM` / `too_many_data_frames`.
  Default clients now have up to 1,024 extra queued small-response slots per
  connection, one per stream. Their maximum visible payload is 261,120 bytes;
  event and stream metadata and potentially larger shared backing allocations
  are additional, so this is not a peak-heap bound. On source
  [3cfc1311](https://github.com/mingley/pure-protobuf/commit/3cfc13110f960ac963df2b6a44391c18208fc7d4),
  [wire tests](https://github.com/mingley/pure-protobuf/actions/runs/42749098354)
  covered bursts through 1,024 and the 1,127/1,128 boundary for 9-byte frames;
  a [separate Channel test](https://github.com/mingley/pure-protobuf/actions/runs/42749129779)
  covered 1,024 parked responses after a transparent redial. Explicitly
  setting `ChannelConfig::data_frame_budget` disables the reserve, including
  when set to the default value. These tests do not establish a total-memory
  bound.
- **Discarded non-final DATA:** With a configured budget of 512 units, a
  [wire test](https://github.com/mingley/pure-protobuf/actions/runs/42736051229)
  on source 713 discarded two 9-byte non-final DATA frames after either a
  local reset or a response-body drop; the later valid 9-byte frame on another
  stream triggered `too_many_data_frames`. That no-read saturation behavior
  remains with the shared configured budget. A successful small DATA read can
  now credit previously discarded charges in overhead units; clearing a queue
  adds no read credit. See [resource budgets](resource-budgets.md) for the
  per-read limit and tradeoff.
- **Reset-discard final DATA:** The
  [receive path](../pbrs-grpc/src/h2_backend/proto/streams/streams.rs) does
  not charge final DATA. In a
  [bounded wire witness](https://github.com/mingley/pure-protobuf/actions/runs/42748889811),
  both source 713 and 3cfc accepted 1,024 repeated 9-byte final DATA frames
  after a local reset at a configured budget of zero; a separate probe accepted
  101 empty final DATA frames. These finite counts do not establish a rate,
  lifetime bound or total memory usage.
- **DATA after local GOAWAY:** DATA on untracked streams above the local
  GOAWAY cutoff takes a separate shutdown path. It bypasses the small-DATA
  budget and empty-frame lifetime counter; connection-level flow control
  still applies.

### Observability, ORCA, and Authorization

- **channelz**: the registry tracks live channels, subchannels, servers, sockets, and bounded channel traces; `ChannelzService` serves `grpc.channelz.v1`.
- **binary logging**: `binlog::BinaryLogger` attaches to channels, servers, and routers with filters and optional header/message caps; full payload logging is supported. Early upload rejections record `ServerTrailer`, peer `CANCELLED` trailers stay distinct from local `Cancel` entries, and [sequential retries](service-config.md#what-does-a-retry-look-like-in-the-log) log the request once with the selected response. [Unary hedges](service-config.md#which-server-answered-a-hedged-call) log one request and the selected server's response. [A16 coverage](grfc.md#observability) remains partial for queued sender failures.
- **OpenTelemetry**: the optional `otel` feature provides metrics and tracing observers. Implemented metrics are the A66/A94 basics documented in `otel::Metrics`; retry, message-size, full connection, WRR gauge, xDS, and dynamic-label instruments are still incomplete.
- **ORCA**: per-call trailers and out-of-band ORCA service support `weighted_round_robin`.
- **Authorization**: A43 JSON authorization policies can be enforced on `Server` and `Router`; A59 audit logging hooks ship.

### Explicit Omissions and Boundaries

- **xDS protocol**: omitted. xDS target URIs are rejected; xDS-managed routing should terminate at service-mesh ingress or L4/L7 sidecars.
- **Production qualification**: shipped in source and covered by tests is not the same as fleet- or claim-grade qualification.
- **Edition 2024**: scoped descriptor and generated-consumer support is implemented; repeated/map CLOSED enums fail closed and full typed extensions remain open. The [Edition contract](edition-2024.md) defines the subset. Full conformance is still qualified only through Edition 2023.
- **Service-config scope**: Both native request-streaming shapes resume the same sender after replaying [bounded input](service-config.md#63-replay-byte-budget-rt-06). Externally supplied Tower input streams still need caller-managed replay.

For a consolidated cross-framework comparison matrix, see
[docs/guides/comparison.md](guides/comparison.md).

## Unfinished

Tracked in [TODO.md](../TODO.md) and [ROADMAP.md](ROADMAP.md). The notes above
document shipped behavior and explicit omissions; they are not an open work
queue.

Still open: complete Edition 2024 and typed extensions; generated borrowed
views; the full upb-compatible kernel; xDS; remaining format/telemetry
coverage; and sustained production and comparative performance evidence.
The completed QG-05 compatibility recovery and QG-07 guide checks do not
close those qualification gates. CRL and SPIFFE verification, service-config
retries, hedging, channelz, binary logging, ORCA, authorization and optional
OpenTelemetry hooks exist in source. Their limits remain documented in the
[gRFC matrix](grfc.md) and the [living gap audit](gap-audit.md).

## Skipped rust/test/shared files

- `ctype_cord_test.rs`
- `gtest_matchers_test.rs`
- `no_internal_access_test.rs` (`__internal` is a module)
- `package_disambiguation_test.rs` (empty)
- `extensions_test.rs` (edition 2024 proto)
- edition2023 `str_view` cpp VIEW (ordinary string)
- `proto!` `#[cfg(bzl)]` qualified paths

## Publish

Only [`.github/workflows/release.yml`](../.github/workflows/release.yml)
publishes crates. It runs on `v*` tags or confirmed dispatch after required CI
on that SHA. `main` pushes do not publish.

Crates.io Trusted Publishing exchanges the release workflow's GitHub OIDC
identity for a short-lived `CARGO_REGISTRY_TOKEN` when configured on crates.io,
with `CRATES_IO_TOKEN` fallback in `publish` mode while external publisher
configuration and the hosted provenance rehearsal remain tracked by QG-09.
See [RELEASE.md](RELEASE.md). Do not publish as `protobuf`. Nearby name `pb-rs`
is quick-protobuf.
