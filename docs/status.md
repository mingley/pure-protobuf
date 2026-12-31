# Compatibility and deployment

| Area | Supported | Boundaries |
| --- | --- | --- |
| Generated Rust | Proto2, proto3, Editions 2023 and 2024, well-known types, binary, JSON and text | Every extension has a typed identifier. [Extensions of messages from another crate](edition-2024.md#extensions) have limits. |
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
  The optional `xds` feature adds [xDS routing](guides/xds.md), cluster TLS and
  load reports for clients, and TLS and access rules for servers. The [operations guide](guides/operations.md)
  covers health, reflection and errors. See [gRFC coverage](grfc.md) for
  channelz, logging and OpenTelemetry limits.

## Verified

These are historical results for specific sources. A passing check is
not a production certification. See the [release checklist](release-readiness.md)
for outstanding workload, resource and duration requirements.

### Workspace and CI

[Quick checks](../.github/workflows/quick.yml) run on commits to main and
pull requests. [Full tests](../.github/workflows/main.yml) also run on main.
[Release CI](../.github/workflows/ci.yml) includes Rust 1.85
for core and native gRPC, Rust 1.88 for the Tonic adapter, compatibility,
package and protocol checks. [Release workflow](RELEASE.md)

### Protobuf compatibility

On December 20, 2026 Google's v35.1 runner tested schemas through Edition 2023
at [932a4fe7](https://github.com/mingley/pure-protobuf/commit/932a4fe7a5da3cbc75593e90bd9305fb2c220dbb).
Preserving [unchecked declarations](evidence/scheduling-20261219/extensions/unchecked/)
left all five profiles unchanged from [88708379](evidence/scheduling-20261219/extensions/compiled/).
The [same-invocation descriptors](evidence/scheduling-20261219/extensions/results.csv) matched the earlier set byte for byte.
All three binary-only profiles skip JSON and text and fail the complete-suite
check. The [cross-crate test](evidence/upload-20261219/imported.sh) also
checks that a registration affects only its generated host type.

The [extension comparisons](evidence/kernel-rpc-20261219/extensions/results.csv)
also cover 54 JSON and text cases checked against Google C++. These
use known descriptors. Unregistered wire extensions remain unknown fields.

| Bindings | Required runs | Recommended run |
| --- | --- | --- |
| [Native pbrs](evidence/scheduling-20261219/extensions/unchecked/native.json) | Both passed 5,631 binary and JSON cases and 909 text cases | All 6,540 passed |
| [Google Rust, binary only](evidence/scheduling-20261219/extensions/unchecked/rust-out.json) | Both passed 2,834 cases and skipped 3,705 | One failure on [UTF-8 extension 133](upb.md#protobuf-conformance-by-rust-backend) |
| [Google Rust, registered string extensions](evidence/scheduling-20261219/extensions/unchecked/rust-out-registered.json) | Both passed 2,835 cases and skipped 3,705 | Same counts |
| [Google Rust, embedded descriptors](evidence/scheduling-20261219/extensions/unchecked/rust-out-embedded.json) | Both passed 2,835 cases and skipped 3,705 | Same counts |
| [Google Rust, formats adapter](evidence/scheduling-20261219/extensions/unchecked/rust-out-formats.json) | Both passed all 6,540 cases | All 6,540 passed |

The [shared consumer suite](codegen-compatibility.md#local-execution)
covers 239 tests across 21 upstream suites and 15 local recursion tests.
See exclusions below.

### gRPC interoperability

The [native endpoints](https://github.com/mingley/pure-protobuf/commit/a15805d2709e9b12c51eb2d12f354a8d02e2d813)
passed 18 native and 28 cross-language cases on each of plaintext and TLS
with the [pinned Go peer](../tests/interop/README.md). Eight compression
cases were unsupported with Go in each matrix. Compression ran between
the native endpoints. The separate
[retry check](../tests/interop/README.md#retry-replay-and-throttling)
completed seven calls in nine attempts with each client on Go 1.25.3.

The [Tonic 0.14.6 matrix](evidence/scheduling-20261219/tonic-cancel/)
passed 56 plaintext cases with Prost and pbrs messages. The 16
unsupported cases cover per-message compression. Canceling an upload
after one reply uses test-only request middleware. A separate test
checks the reset at the server. The [earlier 180 outcomes](evidence/scheduling-20261219/candidate-interop.csv)
predate this coverage. These runs measure compatibility only.

### Slow readers

At 7d65afde the [debug and release runs](evidence/scheduling-20261219/README.md#slow-readers)
completed 278 slow-reader cycles with the original 300 ms server deadline
and 19 mixed cycles with TLS, gzip and a 3 s deadline. Every drain reached
zero active calls, tracked bytes and permits. These runs lasted about
30 seconds each. At 445189af two release runs requested 90 seconds each.
All 215 reader and 28 mixed cycles drained. [Earlier timeouts](resource-budgets.md#http2-resource-checks)
match CPU contention on the test host. No lost wakeup was found. The 24-hour qualification is open.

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
