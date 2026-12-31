# Release readiness

This page is for maintainers. It records the versions on crates.io and lists what
must pass before the next release. The `main` branch is ahead of these versions:
it is `pbrs` 0.3.0 with `pbrs-grpc` and `protobuf-tonic` 0.2.0, not yet released.
Two crates join them for the first time: `protobuf-tonic-build` and
`protobuf-tonic-derive`, both 0.2.0.

<a id="candidate-versions"></a>
## Published versions

The [December 10 release](https://github.com/mingley/pure-protobuf/actions/runs/48477112514)
published the following crates from [065dea4](https://github.com/mingley/pure-protobuf/tree/065dea442747afacab6c224c8f9ac1977c3082e1).
Use the [release notes](../CHANGELOG.md#unreleased) to check which changes
still require a source checkout.

| Published crate | SHA-256 |
| --- | --- |
| [pbrs 0.2.4](https://crates.io/crates/pbrs/0.2.4) | `ceb3d58d1e61f5716ab9e71c4798f5660848b6644d767648c496aae64350c5f3` |
| [pbrs-grpc 0.1.3](https://crates.io/crates/pbrs-grpc/0.1.3) | `0d414687f6bcefe418f7fcc0af67e58ba57b5039e0fbddd415ecae90abf9041c` |
| [protobuf-tonic 0.1.3](https://crates.io/crates/protobuf-tonic/0.1.3) | `5aa1da123ee697e1a637f017e86c8c08977239e068e1855bf300e5290a192750` |

[Previous rehearsals and archive checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/release-readiness.md)

## Release checklist

1. **Freeze the supported profiles and known gaps.** Core has no transport
   requirement. Bounded native deployments may use external discovery and load
   balancing; dynamic endpoint and retry claims have additional gates. The
   tonic adapter needs its own interoperability evidence.
2. **Complete sustained qualification (for production promotion).** Apply
   the [production qualification rules](ROADMAP.md#production-qualification):
   24-hour qualification, a 7-day controlled soak, two independent adopter
   workloads, rollback triggers, and a rollback rehearsal. Meet the applicable
   [resource and security requirements](plan/world-class/tasks.json) (tasks QG-06 and QG-08), including finite
   resource and recovery bounds and the security packet with at least
   24 aggregate CPU-hours of fuzzing. Retain failures, seeds, and exclusions.
   For native transport workloads, follow the
   [resource campaign commands](resource-campaign.md).
3. **Record promotion and support decisions.** Obtain operator and maintainer
   signoff for each profile. Approve the maintenance owner, response
   expectations, supported versions, and upgrade policy. The
   [support policy](support-policy.md) remains proposed. A 1.0 proposal also
   needs API compatibility review and a maintenance commitment.
4. **Pass every required CI job on the final SHA.** The
   [required checks](RELEASE.md#required-ci) include semver, interop,
   conformance, `grpc-web`, `i686` transport, toolchains, dependency audit, and
   isolated package consumers. Failed or skipped required jobs block
   publication.
5. **Rehearse the final packages and provenance.** Verify all five archives,
   the SBOM, `release-context.json`, its CI authority, and the
   [artifact attestations](RELEASE.md#provenance-rehearsal-and-verification).
   Local packaging does not replace hosted rehearsal. Recorded checks in
   [status](status.md) apply to the source revisions they name.
6. **Publish through the sole release workflow.** Confirm Trusted Publisher
   settings separately for each published crate, and a token for the
   [two new ones](RELEASE.md#crates). Follow
   [cutting a release](RELEASE.md#cutting-a-release) with an annotated signed
   tag that GitHub marks verified and whose version matches a manifest.
7. **Verify all five uploads.** Confirm each new crates.io version and the
   release artifacts identify the qualified source. Follow
   [same-tag recovery](RELEASE.md#recovery) after a partial upload.

<a id="target-portability"></a>
### Target portability (`i686` and non-x86-64/AArch64)

Built-in TLS (`rustls-graviola` 0.2.1) is enabled on `x86_64` and `aarch64`
(after an earlier unconditional dependency failed `i686` checks at
[`f73b85d`](https://github.com/mingley/pure-protobuf/actions/runs/42787512926)).
On other architectures, built-in TLS constructors return `UNIMPLEMENTED` after
preliminary checks, while plaintext and caller-owned rustls configurations
(`ClientTls::from_rustls` / `ServerTls::from_rustls`) remain available where the
target and chosen provider support them. The
[required `i686` CI cells](https://github.com/mingley/pure-protobuf/actions/runs/42810163563)
(and [earlier prototype](https://github.com/mingley/pure-protobuf/actions/runs/42789266070))
exercise plaintext RPC, built-in TLS error ordering, and caller-configured mTLS
on Rust 1.85 and stable; they must pass again on the final release SHA.

## Production checks

Verify [transport memory](resource-budgets.md) with the intended limits and
workload, including slow readers and resets. Include [retry commitment](retry-contract.md),
[logging and peer interoperability](grfc.md) in qualification. A performance
comparison also needs [matched work and controlled hosts](benchmark-contract.md).

## Next steps

- [Cut a release](RELEASE.md#cutting-a-release)
- [Roadmap](ROADMAP.md): what wider deployment still needs
- [Support policy](support-policy.md)
