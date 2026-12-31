# Support policy

This page says which versions get fixes, which Rust versions work, and which
APIs you can build on.

**This is a proposal.** The maintainer has not approved an owner or response
times. Until then, it describes current practice and targets, not promises.

## On this page

- [Supported versions](#supported-versions-and-msrv)
- [Deprecation](#deprecation)
- [Stable API surface](#stable-integration-surface)
- [Fixes and yanked versions](#patch-and-rollback-per-crate)
- [What a release must pass](#release-evidence-requirements)
- [Dependencies and licenses](#source-and-license-provenance)
- [Who maintains this](#maintenance-owner-proposed)

<a id="supported-versions-and-msrv"></a>

## Supported versions

Fixes go to the [latest published version](release-readiness.md#published-versions)
of each crate. A pre-release is supported only while it is the newest one.

| Crate | Minimum Rust | CI job that checks it |
| --- | --- | --- |
| `pbrs` | 1.85 | `msrv-core` |
| `pbrs-grpc` | 1.85 | `msrv-core`, `grpc-i686` |
| `protobuf-tonic`, `protobuf-tonic-derive`, `protobuf-tonic-build` | 1.88 | `msrv-tonic` |

Some `pbrs-grpc` features need a newer Rust: 1.87 for `zstd`, and 1.88 for
`tonic` and `tonic-gzip`. Compression with gzip needs neither feature.

Raising a minimum is the maintainer's decision. The manifest, this table and
the release notes must change together.

Support for a [Protobuf edition](edition-2024.md) is separate. Do not infer it
from a crate version or a Rust edition.

## Deprecation

The [stable API surface](#stable-integration-surface) can grow at any time.
Before anything in it is removed, renamed or changed incompatibly:

1. A published release marks it deprecated.
2. It keeps working through at least the next published release.
3. Migration notes explain the replacement.
4. The version number changes in a way that Cargo treats as breaking.

Other public APIs can change in a `0.x` minor or alpha release, and the release
notes list every removal. After 1.0, a deprecated API will work for at least
one more minor version.

<a id="stable-integration-surface"></a>

## Stable API surface

The deprecation rule covers these paths, with their documented constructors,
builder methods, trait methods and public associated types.

- **TLS injection:** `pbrs_grpc::{Identity, ServerTls, ClientTls,
  TlsHandshakeInfo, PeerIdentity}`, the `serve_tls*` entry points on `Server`,
  `Router`, and `Incoming`, and the `connect_tls*` entry points on `Channel`.
  `ServerTls::from_rustls` and `ClientTls::from_rustls` keep the provider and
  verification policy of your configuration. You must set up peer
  authentication yourself. See the
  [contract for your own configuration](decisions/caller-rustls-config.md).
- **Resolution and load balancing:** public items under
  `pbrs_grpc::resolver`, public policies and factory traits under
  `pbrs_grpc::lb`, `Target`, and the resolver/LB configuration methods on
  `Channel` and `ChannelConfig`.
- **Interception:** `Interceptor`, `ResponseInterceptor`,
  `ClientInterceptor`, `Intercepted`, `ServiceExt`, `Outgoing`, and the
  `intercept`/`on_response` entry points on channels, services, and servers.
- **Tower adapters:** `pbrs_grpc::tower_client::{UnaryService,
  ServerStreamingService, ClientStreamingService, BidiService}`,
  `pbrs_grpc::tower_server::{RouterService, TowerBody}`, and their conversion
  entry points.
- **Codec contracts:** `pbrs_grpc::codec::CodecMessage`, the optional
  `pbrs_grpc::codec::prost` adapters, and
  `protobuf_tonic::{ProtobufCodec, ProtobufEncoder, ProtobufDecoder}`.
- **Generated-code runtime:** the `pbrs` traits and types referenced by emitted
  source (`Message`, `Parse`, `Serialize`, `WireOut`, `RawMessage`, proxy,
  repeated/map/string/unknown-field types, and the public `runtime`, `rt`,
  `prelude`, and `gen_support` paths). Generator output and runtime from the
  same supported release line are a compatibility pair; generated source may
  use only public paths in this contract.

[Full CI](../.github/workflows/ci.yml) compares the public API of the
three published crates with their published versions, using a pinned `cargo-semver-checks`
0.50.0. It allows additions. Changing that pin needs a new review.
[Run full CI](RELEASE.md#required-ci) to see the result for a revision.

The comparison does not cover generated source. The `runtime` module is hidden
from rustdoc, and bindings from Google's generator need a
[preparation step](upb.md#prepare-google-generated-bindings).

<a id="patch-and-rollback-per-crate"></a>

## Fixes and yanked versions

- A security or soundness fix ships alone, as the next patch or alpha of the
  affected crate.
- Older minor versions get no backports, unless the maintainer approves an
  exception that names the versions.
- A version is yanked only when it does not build, is unsound, or has a
  security hole without a workaround. A failed publish is
  [resumed](RELEASE.md#recovery), not yanked.
- An adapter requires the core version that it was tested with. The release
  checks that before packaging.

<a id="release-evidence-requirements"></a>

## What a release must pass

The [required CI jobs](RELEASE.md#required-ci) must pass on the exact commit
that is released. They cover:

- formatting, strict Clippy and the workspace tests
- gRPC-Go and C++ interoperability
- Protobuf conformance, with the reports kept
- minimum Rust versions and macOS
- packages built in isolation, and generated files without drift

A rehearsal of the publish comes before any real upload.

<a id="source-and-license-provenance"></a>

## Dependencies and licenses

- Every dependency comes from crates.io. [deny.toml](../deny.toml) rejects git
  sources and other registries.
- Allowed licenses are Apache-2.0, MIT, BSD-3-Clause, ISC, Unicode-3.0 and
  Zlib, with one recorded exception for `webpki-roots`.
- CI and the [dependency audit](../scripts/pure-rust-audit.sh) check the
  dependencies and licenses of each shipping profile.
- The publisher packs from a clean checkout and asks crates.io whether the
  version exists. Only an explicit 404 means that it is missing.

<a id="maintenance-owner-proposed"></a>

## Who maintains this

Only the [release workflow](RELEASE.md) publishes. Pushes to `main` never do.

The maintainer has not named an owner yet. The proposed target is to answer a
security report within five business days, through the private advisory thread.
The [security policy](../SECURITY.md) explains how to send one.

## Next steps

- [See what works today](status.md)
- [Upgrade generated code](codegen-compatibility.md)
- [Read the release process](RELEASE.md)
