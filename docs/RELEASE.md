# Release Policy & Publishing

There is **one** crates.io publisher: [`.github/workflows/release.yml`](../.github/workflows/release.yml).
Incremental pushes to `main` do **not** publish.

Use the [release readiness checklist](release-readiness.md) to collect
candidate evidence before following this policy.

[`.github/workflows/release-plz.yml`](../.github/workflows/release-plz.yml) used to
publish on every `main` push when `CRATES_IO_TOKEN` was set. It is disabled.
[`.github/workflows/first-publish.yml`](../.github/workflows/first-publish.yml) is
obsolete (the crates already exist on crates.io) and will not publish.

The publisher prefers [crates.io Trusted Publishing](https://crates.io/docs/trusted-publishing/)
(`rust-lang/crates-io-auth-action` exchanges the workflow's GitHub OIDC identity
for a short-lived `CARGO_REGISTRY_TOKEN`) and falls back to `CRATES_IO_TOKEN`
in `publish` mode until Trusted Publishing is configured on crates.io; dry-run
rehearsals never receive a registry token. The workflow also emits a CycloneDX JSON SBOM,
creates a GitHub build-provenance attestation over the SBOM and packaged crate
archives, retains them as a workflow artifact, and attaches them to tagged
GitHub Releases.

An owner must configure a trusted publisher separately for **each** of the
[crates](#crates) in that crate's crates.io settings. Select
GitHub Actions and enter this repository's owner/name and workflow filename
`release.yml` (leave the environment blank unless the workflow is later moved
to a protected GitHub environment). The crates.io configuration is an external
operator prerequisite: source configuration alone cannot enable publication.

## Support and security policy

Supported versions, MSRV, deprecation, per-crate patch/rollback, and
provenance rules live in [the support policy](support-policy.md)
(proposed, pending owner approval). Vulnerability reporting and
response targets live in [the security policy](../SECURITY.md).

## Crates

The publisher uploads these in the order shown. Read each version from its
`Cargo.toml` at the release SHA.
[Documentation checks](../tests/documentation.rs) require the adapters to
share a version and a published baseline. The core version is independent.

| Crate | Role |
|---|---|
| `pbrs` | Core kernel. Publish first. |
| `protobuf-tonic-derive` | Derive macro that `protobuf-tonic` re-exports. No dependency on our other crates. |
| `protobuf-tonic` | tonic adapter. Depends on the `pbrs` and `protobuf-tonic-derive` versions in its manifest. |
| `pbrs-grpc` | Native gRPC kernel. Depends on the `pbrs` version in its manifest. |
| `protobuf-tonic-build` | Build script crate for Tonic users who keep Prost messages. Its output needs `protobuf-tonic`, so it goes last. |

`protobuf-tonic-derive` and `protobuf-tonic-build` have never been published.
A trusted publisher can only be added to a crate that exists, so their first
upload needs `CRATES_IO_TOKEN`. Add them to the `semver` job in the commit that
records their first published version.

`examples/greeter` is `publish = false`.

Current source crates declare Rust language Edition 2024; their existing
`rust-version` floors (1.85 for core/native, 1.88 for tonic) still require
the corresponding MSRV CI jobs. Protocol Buffers Edition 2024 has a separate
[qualified subset](edition-2024.md); full conformance must not be inferred
from the Cargo manifests.

The December 10 release published `pbrs 0.2.4`, `pbrs-grpc 0.1.3`
and `protobuf-tonic 0.1.3` from `065dea4`. Use the registry digests for
the shipped packages. The local rehearsal had separate adapter digests.
[Published archives](release-readiness.md#published-versions) · [Unreleased changes](../CHANGELOG.md#unreleased)

A `v1.0.0` tag does not promote the adapters. From the older `0.1.0-alpha.2`
release on, both adapters build from checked
descriptor sets without `protoc`; the older `0.1.0-alpha.1` archives still
need it.

## Next coordinated all-crate release

Choose a fresh source commit for the next release and record its SHA in
the [release checklist](release-readiness.md#release-checklist). Select the
corresponding branch for the hosted Release rehearsal. Verify the source
and archive digests in the resulting attestation before signing.

The next production-ready release must publish **new versions of all five**
[crates](#crates). Before tagging, update every
package version and both adapters' `pbrs` dependency requirements, then
validate the lockfile, package contents, unpacked consumers, and exact-SHA
required CI. Rehearse all five packages with the existing dry-run publisher.
Do not trigger the publisher until each crate's applicable qualification and
promotion evidence has been reviewed.

Keep that release **small and cohesive**. Choose compatible version increments
for the core and the adapter pair. Limit release claims to qualified profiles.
Review safety, interoperability, package consumers and operator requirements
for the selected source. Later releases can update just the core or the
adapter pair, subject to the adapter dependency preflight.

The [adapter naming decision](decisions/better-tonic.md) keeps `pbrs`,
`pbrs-grpc` and `protobuf-tonic`. New adoption paths use optional features in
those crates, plus the build crate and the derive macro behind it. A future rename would need a consumer migration and publisher
update; it is not part of this release plan.

The publisher checks both runtime and build-time `pbrs` requirements in each
adapter, and the derive macro that `protobuf-tonic` requires, against the
manifest version and local source path **before** packaging or contacting crates.io. Mismatched constraints fail both the dry
run and real upload, leaving idempotent partial-release retries intact. This
preflight uses Python 3.11+ standard-library `tomllib`; it does not replace
the separate requirement that all five package versions be new.

The publisher deliberately skips a name/version already present on crates.io
so partial uploads can be retried safely. A successful workflow with unchanged
manifest versions would **not** meet this all-crate release goal. After the
tagged workflow publishes, verify that each new name/version is present on
crates.io and that the workflow recorded all five on the same release SHA.
Adapters remain free to use different versions from the core crate.

## CI budget and release qualification

Routine pushes and pull requests run [Quick checks](../.github/workflows/quick.yml)
on one Linux runner with a 15-minute limit. The job checks formatting, planner
and release policy, documentation links, Rust libraries and native wire tests.
When all changes are Markdown, archived material under `docs/evidence/`
or either [foundation](plan/tasks.json) or [world-class](plan/world-class/tasks.json)
task list, Quick runs format, planner, policy and link checks and skips the
library and wire tests. [Planner lint](../scripts/plan-lint.py) checks both
task lists on every run. Other JSON, workflow edits and changes to runtime
or benchmark code outside the archive retain the Rust suites. Quick checks
the whole push and keeps both suites if it cannot recover the base commit.

The [full suite](../.github/workflows/ci.yml) does not run on pushes. One run
used 116 runner-minutes on December 31, 14 of them on macOS. Start it once a
piece of work is finished, tested locally and pushed:

```sh
gh api -X POST repos/mingley/pure-protobuf/actions/workflows/ci.yml/dispatches -f ref=main
```

It tests the head of the branch at that moment. First check whether a run
already covers the commit, because other work may have included it. A run in
progress always finishes. If more requests arrive for the same branch, only the
newest waits, and its run covers the others.
[Run and job times](https://github.com/mingley/pure-protobuf/actions/runs/52937927215)

Across the 100 first-parent commits ending at `c0daf5a`, 33 individual
diffs matched the previous docs rule. Including both task lists matched
25 more. A push can include multiple commits, so this count shows how
often the rule applies. Actual runner use depends on how changes are grouped.

On December 7 an evidence-only push passed in 36 seconds. The preceding
workflow change ran the Rust tests and passed in 2 minutes 22 seconds.
[Evidence-only run](https://github.com/mingley/pure-protobuf/actions/runs/47843153325) ·
[Workflow-change run](https://github.com/mingley/pure-protobuf/actions/runs/47842610703)

The ten successful main Quick runs through `3c86a3d` each used one Linux
job. Median job time was 2 minutes 16 seconds, with a range of 31 seconds
to 2 minutes 40 seconds. The last full Release rehearsal used 16 jobs and
117.7 combined runner-minutes across Linux and macOS. These figures measure
elapsed job time. [Per-job timings and GitHub runs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/ci-runner-time-20261207.csv)

Pull requests that touch the selected HTTP/2 kernel paths also run focused
Miri checks. Compatibility, broader Miri, performance and parity campaigns
are available on demand. On `f1677ea`, the one routine Linux job
took 1 minute 43 seconds. In its release rehearsal the Linux
`cargo test --workspace` step alone took 30 minutes 56 seconds. The rehearsal
invokes full CI once, so a separate full `ci` dispatch for the same candidate
repeats that work.
[Quick check timing](https://github.com/mingley/pure-protobuf/actions/runs/47179497910/job/144514461529) ·
[Release test timing](https://github.com/mingley/pure-protobuf/actions/runs/47180796474/job/144519207982)

Choose a workflow according to the decision you need to make:

| Decision | What to run |
|---|---|
| Is this change ready for development on main? | Push the commit or open a PR. Quick checks run automatically. |
| Is main healthy? | Read the latest `ci` run on main and compare its commit with the head. |
| Is finished work ready to build on, or do we need a full result for a source? | Manually dispatch `ci` for the selected ref. |
| Is a specific crate candidate ready to sign? | Dispatch `Release` with `dry_run=true`. It runs the full matrix, packages all five crates and attests the archives for that commit. |
| Should the approved candidate be published? | A maintainer pushes a verified signed version tag to the qualified SHA. |

Publishing decisions belong to an immutable commit. Development can continue
on main while a candidate is being checked. Record the SHA from the rehearsal
and sign that SHA, even if main has since advanced.

## Required CI

The [release workflow](../.github/workflows/release.yml) calls
[the full CI matrix](../.github/workflows/ci.yml) on the same SHA for a
tag or an explicit rehearsal. All required jobs must pass.

| Job | What it runs |
|---|---|
| `semver` | Pinned `cargo-semver-checks` compares each crate with its [latest published archive](release-readiness.md#published-versions) under `--release-type minor`. A failed check blocks publication. |
| `test` | fmt, strict Clippy for core and gRPC/tonic/example targets, fail-closed Python interop/benchmark/publisher and checked Edition 2024/v4 benchmark binding integrity contracts, serial standalone rpc-bench/tonic-bench correctness tests (not performance gates), docs `-D warnings` |
| `workspace` | `cargo test --workspace`, split into parallel shards by [ci-test-shard.py](../scripts/ci-test-shard.py). `--list` prints a shard's tests without running them |
| `fuzz-smoke` | Builds and briefly runs the HTTP/2 frame fuzz target |
| `grpc-web` | Native gRPC-Web protocol integration tests with the `grpc-web` feature enabled. |
| `grpc-interop` | pinned grpc-go and Go toolchain (version from `go.mod`), native directions, eight HTTP/2 negative-case adapters, and server framing/TLS probes; required matrix rows must pass |
| `grpc-interop-cpp` | pinned C++ peer in both directions: 14 standard and 4 compression cases per direction, with binary digests and retained logs |
| `conformance` | `./scripts/conformance.sh` runs the binary reported by Cargo, including when `CARGO_TARGET_DIR` or `build.target` is configured. Two required passes and one recommended pass must each record 5,631 binary/JSON and 909 text cases. A fresh invocation clears previous pass logs, so a failed build produces an incomplete report. CI also checks bundled bindings and adapter descriptor/codegen parity with pinned protoc. |
| `msrv-core` | rustc **1.85**: `cargo test -p pbrs --lib` and `cargo test -p pbrs-grpc --lib` |
| `grpc-i686` | Rust 1.85 and stable: i686 native build, built-in TLS error ordering, plaintext RPC, and caller-configured TLS and no-downgrade controls; stable also checks all features. |
| `msrv-tonic` | rustc **1.88**: tests of `protobuf-tonic`, its derive macro and its build crate. Then [tests/prost-swap](../tests/prost-swap/) compares accelerated Prost messages with Prost and runs one application under both build crates, and the [Tonic codec benchmark](../rpc-bench/tonic-codec/) must compile. |
| `macos` | stable, `brew` protoc: `pbrs-grpc` `tcp::tests`, `--test pbrs_build`, `--test onboarding` |
| `package-consumers` | `cargo test --test package_consumer`: assert the core archive excludes unrelated `third_party/`, docs and tests, then unpack all `.crate` archives outside the workspace and build consumers |
| `dep-audit` | `scripts/pure-rust-audit.sh`: check the all-feature, all-target normal/build dependency graphs of core, native gRPC, tonic, its build crate and codegen for denied native build dependencies, unapproved `links` keys and licenses |
| `generated-output` | onboarding `committed_hello_and_wkt_copies_match` and `codegen_stub_flavours_are_explicit` |

A failed or skipped required job blocks publish. Do not treat a previous green
`main` run as sufficient.

To update the bundled core bindings, first provision the recorded protobuf
source and matching compiler with `./scripts/conformance.sh`, then run
`./scripts/regen-generated.sh`. Generation stages the full output separately,
formats it with Rust Edition 2021, and updates only the 13 registered flat
binding files, including FieldMask. The handwritten `src/generated/mod.rs`
and unrelated tracked or untracked files are preserved. Unchanged bindings
are not rewritten. `./scripts/regen-generated.sh --check` generates into a
temporary directory and fails on binding drift without editing those files.
Both modes reject source SHA, source cleanliness, build stamp, or compiler
version mismatches. They use `target/conformance-build/protoc`, never an
arbitrary compiler from `PATH`. For regeneration, `CARGO_TARGET_DIR` controls
only the Rust plugin's build artifacts. The plugin executable comes from
Cargo's current build-artifact record, so a configured Cargo target cannot
silently select an older plugin from the default target directory.

Superseded direct `main`/PR CI runs cancel to avoid spending runner time on
outdated SHAs. The reusable CI invoked by `Release` is not cancelled by a later
development push; the publisher still requires every job on its exact SHA.

## Cutting a release

1. Set `version` in the crate manifest(s) you intend to publish. For the
   **next coordinated release**, all five versions must be new and both
   adapters must require that core version. In later per-crate releases,
   unchanged package versions can be skipped only if both adapters' runtime
   and build dependency requirements still match the core manifest. A new
   core version needs aligned source requirements even if an adapter version
   stays put; verify that its *already-published* requirement admits the new
   core, and never claim a skipped adapter gained unpublished source changes.
2. Land the version changes, changelog and [candidate record](release-readiness.md).
   When an owner selects a candidate, dispatch `Release` on the candidate ref
   with `dry_run=true`. Record and verify the exact SHA in its provenance
   artifact before signing.
3. Sign an annotated tag on the SHA with `v` plus a version that **matches at least one** crate
   manifest (for example `v0.2.2` for `pbrs` `0.2.2`, or
   `v0.1.1` for an adapter). Push the tag only after qualification:
   ```bash
   git tag -s v0.1.1 "$qualified_sha" -m 'Release v0.1.1'
   git push origin v0.1.1
   ```
   The workflow rejects lightweight tags, unsigned tags, and signatures that
   GitHub does not mark verified. The signed tag object's name must match
   the requested release tag. The verified annotated tag must point
   directly to the commit that passed CI and was checked out for publication.
4. The tag run re-executes required CI, obtains a short-lived crates.io token
   through OIDC, then runs `./scripts/publish-crates.sh`
   in the [order above](#crates). Already-published
   name/version pairs are skipped. After each upload it waits for the
   crates.io index before the next crate.
5. It packages all five crates, records the source SHA, release mode and CI
   authority in `release-context.json`, generates a CycloneDX JSON SBOM, and
   requests a GitHub build-provenance attestation for those artifacts. On a
   successful tag publish it creates a GitHub Release containing the `.crate`
   archives, context record and SBOM. The attestation remains independently
   verifiable through GitHub's artifact-attestation API and CLI.

Publishers are serialized (`concurrency: crates-io-publish`) so two tags cannot
upload at once. Automatic and manual dry runs use a separate group for each
SHA, so they cannot displace a queued publication.

<a id="automatic-rehearsal-on-main"></a>

Earlier automatic main-push rehearsals are recorded in
[release readiness](release-readiness.md). New candidates use the explicit
dry-run described below.

### Manual dispatch (rehearsal or confirmed upload)

**Actions → Release → Run workflow**:

- `dry_run` defaults to **true**: the publisher packs each crate with
  `cargo package --no-verify --offline` in a disposable checkout of the
  committed SHA. Adapters resolve the matching local crates there without
  rewriting the source lockfile; the patch does not change packaged manifests
  or real uploads. A fresh runner first fetches cached dependencies (network
  required), but the rehearsal never queries the crates.io **version-status
  API**, uses a registry token, uploads crates or creates a GitHub Release. It
  does generate and retain the same SBOM, `.crate` archives, and provenance
  attestation as the publish path, making dispatch the release rehearsal.
  Uncommitted crate sources fail rather than rehearsing stale code; isolated
  package consumers are checked in CI.
- To upload, dispatch the workflow **on a signed `v*` tag**, set `dry_run` to
  **false**, and type `publish` in `confirm`. Anything else fails without
  publishing. This preserves signed-tag provenance during partial retries.

The offline rehearsal uses a private Git worktree. With a fully populated
source checkout it leaves `docs/evidence` on disk only in the original
checkout and compares Cargo's package file list for each crate. If a package
needs an evidence file, including an adapter README from another directory,
the script restores the full committed tree before packaging. A sparse
source checkout uses the full committed tree from the start.

At `3c86a3d`, this staged 2,199 tracked files totaling 57.8 MB. A full
checkout staged 5,257 files totaling 1.13 GB and produced byte-identical
archives for all three crates. These sizes count tracked file contents.
Run the offline Git and Cargo regression fixtures with
`python3 -B -m unittest tests.test_publish_script`.

### Provenance rehearsal and verification

Set `CANDIDATE_SHA` to the full commit SHA under review. In **Actions → Release**,
open the successful dry run for that SHA and set `REHEARSAL_RUN` to the numeric
run ID in its URL. Verify the five crate archives, the CycloneDX SBOM and
`release-context.json` with a current GitHub CLI.

```bash
set -euo pipefail
: "${CANDIDATE_SHA:?Set CANDIDATE_SHA to the reviewed full commit SHA}"
: "${REHEARSAL_RUN:?Set REHEARSAL_RUN to its successful Release run ID}"
repo=mingley/pure-protobuf
dist="$(mktemp -d)"
gh run download "$REHEARSAL_RUN" --repo "$repo" \
  --name "release-provenance-$CANDIDATE_SHA" --dir "$dist"
jq -e --arg sha "$CANDIDATE_SHA" --arg run "$REHEARSAL_RUN" \
  '.mode == "dry-run" and .source.sha == $sha and .source.checked_out_sha == $sha
   and .workflow.run_id == $run and .required_ci.result == "success"' "$dist/release-context.json"
shopt -s nullglob
crates=("$dist"/*.crate)
[[ ${#crates[@]} == 5 ]]
for file in "${crates[@]}" "$dist/pure-protobuf-$CANDIDATE_SHA.cdx.json" "$dist/release-context.json"; do
  gh attestation verify "$file" --repo "$repo" --source-digest "$CANDIDATE_SHA" \
    --signer-workflow "$repo/.github/workflows/release.yml" --deny-self-hosted-runners
done
sha256sum "${crates[@]}"
```

Record the five SHA-256 values alongside the candidate SHA and rehearsal run ID.
The maintainer's signed Git tag selects the qualified source for publication.
After publication, verify each registry archive against the tagged GitHub
Release asset and the tagged publisher's build provenance. Update the
[published versions](release-readiness.md#published-versions) with the verified
archive digests and update the [CI comparison baselines](../.github/workflows/ci.yml)
in the same commit. Run `python3 -B -m unittest tests.test_release_context` to
check the version pins against the release record.

## Recovery

If `pbrs` reached crates.io and an adapter failed (index lag, token, network):

1. Do **not** yank `pbrs` or bump versions just to retry.
2. Re-run the same `release.yml` on the same tag (or dispatch with
   `dry_run=false` and `confirm=publish` on that SHA).
3. The script probes `https://crates.io/api/v1/crates/<name>/<version>` from
   the manifests. Versions already on the index succeed without
   `cargo publish`. Existing versions are packaged again from the selected
   checkout so retries retain all five archives. These are local rebuilds;
   the retry does not compare their bytes with the registry archives.
   Missing versions are published and waited on.
   Only an explicit HTTP 404 means a version is missing: network failures,
   rate limits and other HTTP responses stop the publisher before any upload.

`cargo publish` of a version that already exists would error; the probe makes
the retry idempotent.

## Local packing check

For a fast local packaging-only check, rehearse on a committed SHA without a
registry token or upload:

```bash
DRY_RUN=1 CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=target \
  ./scripts/publish-crates.sh
```

This local command does not have a GitHub OIDC identity and therefore cannot
produce the hosted attestation. Use the dry workflow dispatch for the required
provenance rehearsal.

It packs all five crates in a disposable checkout, reusing the root Cargo target. This does not query crates.io or verify that
the manifest versions are new. Individual packaging checks from a clean tree
are also available:

```bash
cargo publish -p pbrs --dry-run
cargo publish -p protobuf-tonic-derive --dry-run
cargo publish -p protobuf-tonic --dry-run
cargo publish -p pbrs-grpc --dry-run
cargo publish -p protobuf-tonic-build --dry-run
```

Adapter dry-runs fail while the in-tree `pbrs` or `protobuf-tonic-derive`
version is not on crates.io. Isolated consumers of the unpacked `.crate` are
`tests/package_consumer.rs`; it packs all five crates in one `cargo package`
call so adapters resolve the unpublished core without rewriting `Cargo.lock`.
A core change that adapters rely on (for example a new feature) therefore
needs a new core version: an already-published version wins over the local
copy. Expected tarball names follow
`<name>-<version>.crate` from the manifests (for example `pbrs-0.2.2.crate`).
