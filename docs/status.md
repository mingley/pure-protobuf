# Compatibility and deployment

| Area | Supported | Boundaries |
| --- | --- | --- |
| Generated Rust | Proto2, proto3, Edition 2023, well-known types, binary, JSON and text | [Edition 2024](edition-2024.md) is partial. Repeated and map fields with closed enums are rejected. |
| Reflection | Descriptors, dynamic messages and runtime schema lookup | Requires `std`. See the separate [alloc-only profile](guides/alloc-only.md) for generated messages. |
| Google Rust bindings | Experimental `protoc --rust_out` kernel | [Coverage and known differences](upb.md) include recommended UTF-8 extension handling. |
| Native gRPC | Unary and streaming over TCP, TLS, mTLS, Unix sockets and `from_io` | Use prior-knowledge HTTP/2. The [gRFC matrix](grfc.md) tracks partial support. |
| Tonic adapter | Tonic 0.14 with generated pbrs messages | Tonic owns transport and response metadata. See [adapter behavior](../protobuf-tonic/README.md). |

## Deployment boundaries

Built-in `ClientTls::webpki` and `ClientTls::ca` verify servers. There is no
skip-verify constructor. `ClientTls::from_rustls` keeps the caller's verification policy.
Supply an authenticating verifier and negotiate ALPN `h2`. Disabling verification
is unsupported. See [TLS platform support](release-readiness.md#target-portability)
and the [production checklist](guides/production-service.md).

### Messaging and protocol limits

- Native inbound messages default to 4 MiB. Set explicit send and receive
  limits, admission bounds and deadlines. HTTP/2 queue accounting alone
  cannot bound total heap usage. See [resource budgets](resource-budgets.md).
- Only enable [retries and hedging](retry-contract.md) for operations that
  are safe to repeat. Upload replay is bounded. An in-process `from_io`
  channel has no transparent retry or pool.
- Use [DNS or explicit endpoints](resolver-contract.md) for discovery.
  xDS targets are unsupported. The [operations guide](guides/operations.md)
  covers health, reflection and errors. See [gRFC coverage](grfc.md) for
  channelz, logging and OpenTelemetry limits.

## Verified

These are historical results for specific sources. A passing check is
not a production certification. See the [release checklist](release-readiness.md)
for outstanding workload, resource and duration requirements.

### Workspace and CI

[Quick checks](../.github/workflows/quick.yml) run on commits to main and
pull requests. [Release CI](../.github/workflows/ci.yml) includes Rust 1.85
for core and native gRPC, Rust 1.88 for the Tonic adapter, compatibility,
package and protocol checks. [Release workflow](RELEASE.md)

### Protobuf compatibility

Google's v35.1 runner covered schemas through Edition 2023 on
[`4da1f5eab`](https://github.com/mingley/pure-protobuf/commit/4da1f5eab50027fc93687a4a5e9d0fd184c554a7)
on December 19, 2026. Each row links to the runner summary. The binary-only
profiles skip JSON and text, so both fail the full-suite requirement.

After the packed and interleaved decoding changes, all 6,540 cases passed
again in each of three runs on [`22be6a325`](https://github.com/mingley/pure-protobuf/commit/22be6a32584520f47b14cba30254718eb1b01608)
with [native pbrs](evidence/recovered-comparison-20261219/combined-native.json)
and the [formats adapter](evidence/recovered-comparison-20261219/combined-formats.json).

| Bindings | Required runs | Recommended run |
| --- | --- | --- |
| [Native pbrs](evidence/recovered-comparison-20261219/native.json) | Both passed 5,631 binary and JSON cases and 909 text cases | All 6,540 passed |
| [Google Rust, binary only](evidence/recovered-comparison-20261219/rust-out.json) | Both passed 2,834 cases and skipped 3,705 | One failure on [UTF-8 extension 133](upb.md#protobuf-conformance-by-rust-backend) |
| [Google Rust, registered string extensions](evidence/recovered-comparison-20261219/rust-out-registered.json) | Both passed 2,835 cases and skipped 3,705 | Same counts |
| [Google Rust, formats adapter](evidence/recovered-comparison-20261219/rust-out-formats.json) | Both passed all 6,540 cases | All 6,540 passed |

The [shared consumer suite](codegen-compatibility.md#local-execution)
covers 239 tests across 21 upstream suites and 15 local recursion tests.
See exclusions below.

### gRPC interoperability

The [response writer](https://github.com/mingley/pure-protobuf/commit/91b012c87b7bd2753be5500c5a8489869f1cff25)
passed 18 native and 28 cross-language calls on each of plaintext and TLS
with the [pinned Go peer](../tests/interop/README.md). The Go peer has no
compression cases. Those ran between the native endpoints.

The [Tonic 0.14.6 matrix](../scripts/grpc-interop-tonic.sh) passed 54 cases
over plaintext using both Prost and pbrs messages. It excludes per-message
compression checks and midstream cancellation initiated by a Tonic client.

### Slow readers

The [300 ms deadline test](resource-budgets.md#http2-resource-checks)
timed out on both the previous and updated servers. The mixed TLS and
gzip test passed nine cycles with a 3 s deadline. Sustained resource
qualification is still open.

### Public guide recipes (QG-07)

[Onboarding tests](../tests/onboarding.rs) compile consumer examples,
including [operations](guides/operations.md) and the
[TLS service](guides/production-service.md).
[Run the checks](documentation-map.md) before relying on a particular revision.

## Skipped rust/test/shared files

- `no_internal_access_test.rs` (`__internal` is a module)
- `package_disambiguation_test.rs` (empty)
- `extensions_test.rs` (no cases at the v35.1 pin)
- edition2023 `str_view` cpp VIEW (ordinary string)
- `proto!` `#[cfg(bzl)]` qualified paths


[Earlier verification records](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/status.md) · [Feature comparison](parity.md)
