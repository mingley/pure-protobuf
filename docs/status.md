# What works today

This page lists what you can use, what works in part, and what is missing. It
describes the `main` branch: `pbrs` 0.3, and `pbrs-grpc`, `protobuf-tonic` and
`protobuf-tonic-build` 0.2. Those versions are not on crates.io yet. See the
[published versions](release-readiness.md#published-versions).

## On this page

- [Supported](#supported)
- [Partly supported](#partly-supported)
- [Not supported](#not-supported)
- [Before you deploy](#deployment-boundaries)
- [Verification records](#verified)

## Supported

| Area | What you get |
| --- | --- |
| Schemas | Proto2, proto3, Editions 2023 and 2024, well-known types |
| Formats | Binary, JSON and text |
| Reflection | Descriptors and dynamic messages at runtime |
| gRPC calls | All four call shapes, on client and server |
| Connections | TCP, TLS, mutual TLS, Unix sockets, in memory |
| Compression | gzip and deflate, and zstd with a feature |
| Load balancing | DNS and custom resolvers, eight policies, and your own |
| Retries | Service config policies for all four call shapes, within limits |
| Services | Health, reflection, channelz and authorization policies |
| Tonic | Tonic 0.14 with pbrs messages, through `protobuf-tonic`. A [faster codec](guides/tonic.md#keep-your-prost-messages) for Prost messages, through `protobuf-tonic-build` |
| Prost | Prost messages on `pbrs-grpc`, with a feature |

Start with the [Protobuf guide](guides/first-message.md), the
[gRPC guide](grpc.md) or the [Tonic guide](guides/tonic.md).

## Partly supported

| Area | What is missing |
| --- | --- |
| xDS | Session affinity, SPIFFE bundle maps, ring hash endpoint keys. [All limits](guides/xds.md#limits) |
| Hedging | Unary calls only. [Service config](service-config.md) |
| Streaming retries | Stop once the response starts. Uploads replay from a bounded buffer. [Contract](retry-contract.md) |
| gRPC-Web | HTTP/2 only, for unary and server streaming. [Setup](grpc.md#grpc-web) |
| Binary logging and OpenTelemetry | Some attempt-level data. [gRFC matrix](grfc.md#observability) |
| Extensions | Extensions of messages from another crate [have limits](edition-2024.md#extensions). |
| Builds without `std` | Generated messages only, on bare-metal targets. [Alloc-only guide](guides/alloc-only.md) |
| Built-in TLS | x86-64 and AArch64. Elsewhere, bring your own rustls configuration. [Targets](release-readiness.md#target-portability) |
| Bindings from Google's generator | Experimental, and need a build step. [Coverage](upb.md) |

The Tonic adapter leaves transport and response metadata to Tonic. See
[its behavior](../protobuf-tonic/README.md#existing-services).

## Not supported

- HTTP/1.1 connections and HTTP/3. The listener and the client expect HTTP/2
  from the first byte.
- Hedging of streaming calls.
- ALTS, and post-quantum key exchange in the built-in TLS.
- Balancing over TLS with `Endpoint::balance_list`. Use a resolver.
- `prost::Message` on pbrs types. Use the
  [conversion functions](../protobuf-tonic/README.md#existing-services).
- The upb C interface.
- Tonic releases before 0.14.

The [gRFC matrix](grfc.md) has the state of every gRPC proposal, and the
[comparison](guides/comparison.md#omissions) explains what these gaps mean
next to Tonic and gRPC-Go.

<a id="deployment-boundaries"></a>

## Before you deploy

### Verify the peer

The built-in `ClientTls::webpki` and `ClientTls::ca` verify servers. There is
no skip-verify constructor. `ClientTls::from_rustls` keeps the
caller's verification policy, so supply an authenticating verifier and negotiate ALPN
`h2`. Turning verification off is unsupported. The
[production guide](guides/production-service.md) has complete recipes.

<a id="messaging-and-protocol-limits"></a>

### Set limits

- Inbound messages default to 4 MiB. Set limits for sent messages, connections
  and active calls yourself, and give every call a deadline.
- HTTP/2 limits do not bound the memory of the whole process. See
  [resource budgets](resource-budgets.md).
- Enable [retries and hedging](retry-contract.md) only for operations that are
  safe to repeat.
- An in-memory `from_io` channel has no transparent retry and no pool.
- Serve channelz and reflection only where operators can reach them.

## Verified

These are historical results for the source revisions they name. A passing
check is not a production certification. The
[release checklist](release-readiness.md#release-checklist) lists the workload,
resource and duration tests that are still open.

### Workspace and CI

[Quick checks](../.github/workflows/quick.yml) run on commits to main and
pull requests. The [full suite](../.github/workflows/ci.yml) runs when someone
starts it, and before a release. It includes Rust 1.85
for core and native gRPC, Rust 1.88 for the Tonic adapter, compatibility,
package and protocol checks. [Release workflow](RELEASE.md)

### Protobuf compatibility

Google's v35.1 runner tested schemas through Edition 2023 on December 20, 2026,
at [932a4fe7](https://github.com/mingley/pure-protobuf/commit/932a4fe7a5da3cbc75593e90bd9305fb2c220dbb).
Native bindings passed every case. The runner has no Edition 2024 schemas, so
[separate tests](edition-2024.md#verify-support) cover those.

| Bindings | Required runs | Recommended run |
| --- | --- | --- |
| [Native pbrs](evidence/scheduling-20261219/extensions/unchecked/native.json) | Both passed 5,631 binary and JSON cases and 909 text cases | All 6,540 passed |
| [Google Rust, binary only](evidence/scheduling-20261219/extensions/unchecked/rust-out.json) | Both passed 2,834 cases and skipped 3,705 | One failure on [UTF-8 extension 133](upb.md#protobuf-conformance-by-rust-backend) |
| [Google Rust, registered string extensions](evidence/scheduling-20261219/extensions/unchecked/rust-out-registered.json) | Both passed 2,835 cases and skipped 3,705 | Same counts |
| [Google Rust, embedded descriptors](evidence/scheduling-20261219/extensions/unchecked/rust-out-embedded.json) | Both passed 2,835 cases and skipped 3,705 | Same counts |
| [Google Rust, formats adapter](evidence/scheduling-20261219/extensions/unchecked/rust-out-formats.json) | Both passed all 6,540 cases | All 6,540 passed |

The three binary-only rows skip JSON and text, so they fail the check for a
complete suite.

More detail on extensions:

- The five results did not change from [88708379](evidence/scheduling-20261219/extensions/compiled/)
  when [unchecked declarations](evidence/scheduling-20261219/extensions/unchecked/)
  were kept.
- Descriptors made in the [same protoc run](evidence/scheduling-20261219/extensions/results.csv)
  matched the earlier set byte for byte.
- A registration affects only its own host type, also
  [across crates](evidence/upload-20261219/imported.sh).
- [54 JSON and text cases](evidence/kernel-rpc-20261219/extensions/results.csv)
  match Google C++ when descriptors are known. Without them, extensions stay
  unknown fields.

The [shared consumer suite](codegen-compatibility.md#local-execution)
covers 239 tests in 21 of Google's suites and 15 local recursion tests. Some
files are [skipped](#skipped-rusttestshared-files).

### gRPC interoperability

| Peer | Result |
| --- | --- |
| [gRPC-Go](https://github.com/mingley/pure-protobuf/commit/a15805d2709e9b12c51eb2d12f354a8d02e2d813) | 28 cases passed with plaintext and 28 with TLS. Eight compression cases per matrix are unsupported by the Go peer. |
| pbrs-grpc on both ends | 18 cases passed with plaintext and 18 with TLS, with compression |
| [Tonic 0.14.6](evidence/scheduling-20261219/tonic-cancel/) | 56 plaintext cases passed with Prost and pbrs messages. 16 per-message compression cases are unsupported. |
| [C++](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701101) | 36 of 36 cases passed at `9b3b337` on December 7 |

The [retry check](../tests/interop/README.md#retry-replay-and-throttling) with
Go 1.25.3 completed seven calls in nine attempts with each client.

In the Tonic matrix, cancelling an upload after one reply uses middleware that
exists only in the test. A separate test checks the reset on the server. The
[earlier 180 outcomes](evidence/scheduling-20261219/candidate-interop.csv) do
not cover this. These runs measure compatibility, not speed.

### Slow readers

At 7d65afde the [debug and release runs](evidence/scheduling-20261219/README.md#slow-readers)
completed 278 slow-reader cycles with the original 300 ms server deadline
and 19 mixed cycles with TLS, gzip and a 3 s deadline. Every drain reached
zero active calls, tracked bytes and permits. These runs lasted about
30 seconds each. At 445189af two release runs requested 90 seconds each.
All 215 reader and 28 mixed cycles drained. [Earlier timeouts](resource-budgets.md#http2-resource-checks)
match CPU contention on the test host. No lost wakeup was found. The 24-hour qualification is open.

<a id="public-guide-recipes-qg-07"></a>

### Public guide recipes

[Onboarding tests](../tests/onboarding.rs) compile and run examples from the
guides, including [operations](guides/operations.md) and the
[TLS service](guides/production-service.md).
[Run the checks](documentation-map.md) before you rely on a revision.

### Skipped rust/test/shared files

These parts of Google's shared Rust tests do not run here:

- `no_internal_access_test.rs` expects `__internal` to be empty. Here it is a module.
- `package_disambiguation_test.rs` has no tests.
- `extensions_test.rs` has no tests at v35.1.
- The Edition 2023 `str_view` tests use ordinary strings, without the C++ layout.
- The Bazel-only `#[cfg(bzl)]` paths in `proto!` are skipped.

[Earlier verification records](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/status.md)
cover older revisions.

## Next steps

- [Compare with Tonic and gRPC-Go](guides/comparison.md)
- [Prepare a service for production](guides/production-service.md)
- [Read the support policy](support-policy.md)
- [See benchmark results](benchmarks/README.md)
