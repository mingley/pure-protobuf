# Release readiness

This checklist tracks evidence for coordinated releases of all three workspace
crates and the remaining requirements before promoting preview profiles. Follow
the [release policy](RELEASE.md) when cutting a tag, and see the
[promotion matrix](ROADMAP.md#product-scope-and-promotion) for per-profile
promotion gates.

<a id="candidate-versions"></a>

<a id="next-release-candidate"></a>

## Release rehearsals

The December 10 [published versions](#published-versions) came from
`065dea442747afacab6c224c8f9ac1977c3082e1`. The records below describe
pre-publication packages. Changes on main since that release are in the
[unreleased notes](../CHANGELOG.md#unreleased).

### December 10 local rehearsal

[Pinned source](https://github.com/mingley/pure-protobuf/tree/065dea442747afacab6c224c8f9ac1977c3082e1) · [Release notes](../CHANGELOG.md#release-0-2-4)

| Rehearsed archive | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `ceb3d58d1e61f5716ab9e71c4798f5660848b6644d767648c496aae64350c5f3` |
| `pbrs-grpc-0.1.3.crate` | `c2a0b09406e925e0a2280e23c0ee62d335cbbcb6fb8da1eb2ea6a3f54f23d012` |
| `protobuf-tonic-0.1.3.crate` | `da6a7795cec2c4a0ec6a24cb4b34d8ea4efc40cd1ce1a041ff31202ae011b3f9` |

All 449 Git-sourced files matched the candidate. A fresh Cargo home was seeded by `cargo fetch --locked`, and all 167 downloaded registry archives matched the workspace lock. Three applications ran offline against the unpacked crates. The archived gRPC client passed six DNS cases. The cross-version consumer passed unary, client-streaming, server-streaming, bidirectional and `UNIMPLEMENTED` calls against both the workspace and the archives. The unpacked core's string getter preserved the original bytes. [Commands and evidence](evidence/release-candidate-065dea4.json) · [Packaged getter consumer](evidence/kernel-string-view-20261210/archive-consumer.rs)

The preceding `48df038` built all three archives and passed with a populated cache, but a fresh offline application failed dependency resolution before its first RPC. The lock now selects the available Serde 1.0.230 family. Core and native gRPC passed `cargo check --lib` on Rust 1.85 with default features. The Tonic adapter passed the same check on Rust 1.88. Broader performance and production qualification retain their own source and workload records. [Performance and functional audit](gap-audit.md)

**Earlier local release candidate, December 8, 2026 UTC.** The coordinated
`pbrs 0.2.4`, `pbrs-grpc 0.1.3` and `protobuf-tonic 0.1.3` rehearsal
used branch `candidate/pbrs-0.2.4-fcc4d0a` at
`fcc4d0a18e78ab3ff10f96d492d1240e8610b764`. This source adds native A2
DNS selection, the legacy policy fallback and precedence for the modern list.
Its separate owner gate was the **Release** workflow with `dry_run=true`
on that branch. The checks below record its December 8 rehearsal.
[Pinned source](https://github.com/mingley/pure-protobuf/tree/candidate/pbrs-0.2.4-fcc4d0a) ·
[Release notes](../CHANGELOG.md#included-in-the-local-rehearsal-at-fcc4d0a) ·
[Release workflow](https://github.com/mingley/pure-protobuf/actions/workflows/release.yml)

| Offline archive from `fcc4d0a` | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `da9c912059efe2396e6d79a6a0831d7d8b30e050148669b372a134f995416b98` |
| `pbrs-grpc-0.1.3.crate` | `6f9858f4fcbd653b62a3eb6c45a31ae6c3fdd517c2ccbfb599d05caaa8e47a00` |
| `protobuf-tonic-0.1.3.crate` | `a87a435f50c3f2d6a94ab93443ce8f18e414a832dbc4d0d973eab7dc9157bfef` |

All 449 Git-sourced archive members matched this commit. Three unpacked
applications ran offline. The archived gRPC crate passed the four A2 tests
through real channels. A fresh downstream workspace resolved `hostname 0.4.2`
and `pin-project-lite 0.2.19` and passed the live cross-version stub check.
Native runtime tests and the Rust 1.85 build passed locally. The broader
protobuf conformance and other peer captures below are scoped to their
original source revisions.
[Archive provenance, commands and consumer results](evidence/release-candidate-fcc4d0a.json) ·
[Native and grpc-go cases](evidence/grpc-a2-dns-20261208/README.md)

**Earlier local release candidate, December 7, 2026.** The ordinary
branch `candidate/pbrs-0.2.4-6cccf5a` at
`6cccf5ab3a172656658f341c6b59937511f69e7d` remains available. This source corrects the absent-child
serialization loss in the previous candidate and preserves a valid W3C trace
parent when a vendor key repeats. At readback, crates.io still listed
`pbrs 0.2.3` and both adapters at `0.1.2` as their latest stable releases.
Its package and conformance records are pinned to that commit.
[Pinned source](https://github.com/mingley/pure-protobuf/tree/candidate/pbrs-0.2.4-6cccf5a) ·
[Release notes](../CHANGELOG.md#included-in-the-local-rehearsal-at-6cccf5a) ·
[Release workflow](https://github.com/mingley/pure-protobuf/actions/workflows/release.yml)

| Archive from `6cccf5a` | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `27a727f67cee104890287eabe9380302ed0f1334138a7916073713c69097dc62` |
| `pbrs-grpc-0.1.3.crate` | `05b2d1bbd856b82bcffc3841841b1f0ec6ca0088dc22fe455f9eb20e22b1f7c0` |
| `protobuf-tonic-0.1.3.crate` | `a71f19d4307d9060cc5f0981f0dd4bf3a0ca5b0b556ac196e1c29a9ce0edb343` |

All 448 tracked archive members matched Git. Three applications built
and ran offline from the unpacked crates. The live cross-version test
passed all four RPC shapes and the unimplemented-method case with
`pin-project-lite 0.2.19`. The core also passed the Cortex-M alloc-only
build. The single hosted Quick job passed in 136 seconds.
[Package commands, application outputs and resolved versions](evidence/release-candidate-6cccf5a.json) ·
[Quick checks on the candidate](https://github.com/mingley/pure-protobuf/actions/runs/47937520123/job/147042010034)

The native core passed all 6,540 protobuf v35.1 cases through Edition
2023 in two required runs and one recommended run. On the separate
Google-generated path all named responses matched the Google Rust/upb
reference, including 3,705 skips and the recommended string-extension
failure. Eight generated copy cases passed on the new archive and Google.
Five failed on the earlier kernel.
[Conformance by backend](evidence/kernel-google-conformance-20261207/candidate-6cccf5a.json) ·
[Packaged copy controls](evidence/kernel-default-view-copy-20261207/candidate-6cccf5a.json)

The gRPC archives reproduced 37 tracing checks, 32 rich-status results
and 66 binary-log entries from 22 native/grpcio calls. On the optional tracing
path, both repetitions matched the five recorded allocation measurements.
[Tracing and library identities](evidence/grpc-w3c-tracestate-20261207/duplicates/README.md#release-archive-at-6cccf5a) ·
[Rich status](evidence/grpc-rich-status-20261207/README.md#release-archive-at-6cccf5a) ·
[Decoded binary logs](evidence/grpc-a16-header-budget-20261207/README.md#release-archive-at-6cccf5a)

**Earlier local candidate, held after testing.**
`candidate/pbrs-0.2.4-dc94741` records `dc947413d2452968ac7ba366395cb272f5927753`.
It contains the dense-field kernel speedup,
lazy TCP request extensions, and validation of typed gRPC errors.
All three unpublished archives passed their external offline consumers.
All 448 shipped source files matched Git. The exact source passed the
live v1/v2 stub test for every RPC shape, the `UNIMPLEMENTED` check,
the Cortex-M alloc-only compile and all 26 documentation tests. Its one
hosted Quick job passed in 141 seconds. Those checks preceded the
absent-child copy regression.
[Pinned source](https://github.com/mingley/pure-protobuf/tree/candidate/pbrs-0.2.4-dc94741) ·
[Quick job](https://github.com/mingley/pure-protobuf/actions/runs/47923385573/job/146992172145) ·
[Changes included at this source](https://github.com/mingley/pure-protobuf/blob/dc947413d2452968ac7ba366395cb272f5927753/CHANGELOG.md) ·
[Release workflow](https://github.com/mingley/pure-protobuf/actions/workflows/release.yml)

| Archive from `dc94741` | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `a7e2a203719747a1cd90894467e0653b1a32e836ca893919974c1b1664b3b57c` |
| `pbrs-grpc-0.1.3.crate` | `839afca0eaf4db12325b542c4fa52c80a58146361685b5c499acebad858762f7` |
| `protobuf-tonic-0.1.3.crate` | `d047aea2faadbcae94bdd2707416b02e1627d6812b7c42915ad62f7de990e905` |

The native core archive passed all 5,631 binary/JSON and 909 text cases
through Edition 2023 with the v35.1 runner. The Google-generated Rust
testee matched the official Rust peer's 6,540 recorded response variants,
including its skips and one recommended UTF-8 extension failure.
The packaged gRPC library passed 32 rich-status and 22 binary-log RPCs
against grpcio 1.84.0. The handoff bundle with logs and replay commands
has SHA-256 `ea6cedaaf20eafecb4633abf18f5ec9fc62c9549a1e0ceda917cff14fca0b7f4`.
[Archived native and generated conformance](evidence/kernel-google-conformance-20261207/candidate-dc94741.json) ·
[Rich-status calls](evidence/grpc-rich-status-20261207/README.md#release-archive-at-dc94741) ·
[Binary-log records](evidence/grpc-a16-header-budget-20261207/README.md#release-archive-at-dc94741)

**Earlier local release candidate, December 7.** The three
archives at `da138ab2fd4d1bd4673b43ec3faaea62c573ca2e` passed their
isolated offline consumers and the live cross-version stub test. All 448
shipped source members matched Git. The source's single hosted Quick job took
109 seconds. The earlier source remains pinned for comparison at
`candidate/pbrs-0.2.4-da138ab`.
[Pinned source](https://github.com/mingley/pure-protobuf/tree/candidate/pbrs-0.2.4-da138ab) ·
[Quick job](https://github.com/mingley/pure-protobuf/actions/runs/47916474197/job/146967630456) ·
[Release workflow](https://github.com/mingley/pure-protobuf/actions/workflows/release.yml) ·
[Release notes at this source](https://github.com/mingley/pure-protobuf/blob/da138ab2fd4d1bd4673b43ec3faaea62c573ca2e/CHANGELOG.md#unreleased)

| Archive from `da138ab` | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `2076a143d4a8c6f3c9b2f5d45ddb81bf15b2c306597fab9da344a7c7fed702b6` |
| `pbrs-grpc-0.1.3.crate` | `4e717a62bd00d66b698e35f32bf288a6a301ebe0347aac0af1cc3afff66e98b4` |
| `protobuf-tonic-0.1.3.crate` | `980f84af9788fe6e2883a7b9ebe713bbe205757bc9115102b84394f87efc84aa` |

The native executable rebuilt from this core archive passed 5,631 binary/JSON
and 909 text cases in each of the v35.1 required and recommended runs through
Edition 2023. Two compiled applications checked the generated map setter and
an Edition 2024 option import. The native gRPC archive exchanged 22 loopback
RPCs with grpcio 1.84.0. All 66 captured header/trailer records decoded against
the official schema. Balanced and CONNECT integration tests covered additional
TCP peer addresses. The previous `72962a5` archive below also includes
results for the separate Google-generated Rust testee.
[Packaged native conformance and consumers](evidence/edition-2024-import-option-20261207/archive-da138ab.json) ·
[grpcio wire records and replay](evidence/grpc-a16-header-budget-20261207/README.md#exact-release-archive-at-da138ab) ·
[Map performance and Prost comparison](evidence/map-bulk-construction-20261207/README.md)

**Latest full rehearsal, December 7, 2026.** GitHub qualified
`9b3b3377510308e7a9838d18788765a36aaaaf6b` for `pbrs 0.2.4`,
`pbrs-grpc 0.1.3` and `protobuf-tonic 0.1.3`. Both adapters require that
core version at runtime and build time. All three versions were still
unpublished at readback. To release the sparse-field correction or later
changes, select the intended commit and qualify that exact source.
[Qualified source](https://github.com/mingley/pure-protobuf/commit/9b3b3377510308e7a9838d18788765a36aaaaf6b) ·
[Release notes](../CHANGELOG.md#included-in-the-december-7-rehearsal-at-9b3b337) · [Subsequent development on main](../CHANGELOG.md#post-candidate)

The qualified archive contains the earlier experimental Google Rust kernel.
For schemas with affected sparse field numbers it can emit an incorrect tag
or return the default for a present value. Commit `35cb2e0` corrects this on
main. Later development also corrected native gRPC retry accounting for
unary hedges and streaming requests, accepted integer status codes in service
configs, corrected binary logs for segmented messages in both directions,
improved kernel parsing and released retired reflection tables when
applications replace a schema. A release including those changes
needs qualification at its own source SHA.
[Sparse wire examples](evidence/kernel-sparse-fields-20261207/README.md) ·
[Request-stream cases](evidence/grpc-a6-request-stream-throttle-20261207/README.md) ·
[Reflection ownership and measured cost](evidence/reflection-person-20261207/pool-reuse/README.md)

The core recognizes short ASCII strings directly when parsing generated
messages and preserves unknown closed-enum map entries in reflection.
The native adapter adds balanced plaintext hostname dialing and an A61
connection-attempt delay setting. The Tonic adapter picks up the new core.

Rehearsal `47838504760`, attempt 1, passed all 16 jobs. Its 14 required CI
jobs included Linux and macOS, fresh unpacked consumers, semver checks,
protobuf conformance, gRPC-Go and C++ interop. The final jobs selected the
qualified commit and packaged all three crates. The release context records
`dry-run`, an empty tag, and successful reusable CI. Local external consumers
also ran from the unpacked archives with registry networking disabled.
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/47838504760) ·
[Linux suite](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701200) ·
[Packaged consumers](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701733) ·
[Package and provenance](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146729891753)

**Earlier local release candidate, December 7.** Commit
`72962a5f097368509a8495f73464814fd52efb6e` includes owned string keys for
generated maps, timeout-only gRPC retries and received trace metadata in
binary logs. Its three unpublished archives passed offline consumer and live
cross-version tests. All 448 shipped source members matched their Git blobs.
Its single hosted Quick job passed in 95 seconds. The earlier source remains
pinned at `candidate/pbrs-0.2.4-72962a5`.
[Pinned source](https://github.com/mingley/pure-protobuf/tree/candidate/pbrs-0.2.4-72962a5) ·
[Quick checks](https://github.com/mingley/pure-protobuf/actions/runs/47908872291) ·
[Release workflow](https://github.com/mingley/pure-protobuf/actions/workflows/release.yml) ·
[Release notes at the pinned source](https://github.com/mingley/pure-protobuf/blob/72962a5f097368509a8495f73464814fd52efb6e/CHANGELOG.md#post-candidate)

The official v35.1 runner exercised two executables built from the core
archive, with maximum Edition 2023. The native executable passed 5,631
binary/JSON and 909 text cases in each of two required runs and one
recommended run. The Google-generated binary-only testee matched the
recorded official Rust/upb responses on all 6,540 named cases. It skipped
2,796 binary/JSON cases and 909 text cases and retained one recommended
UTF-8 extension-string failure. [Exact-archive source and results](evidence/kernel-google-conformance-20261207/candidate-72962a5.json) ·
[Official testee and extension controls](evidence/kernel-google-conformance-20261207/README.md)

| Archive from `72962a5` | SHA-256 |
| --- | --- |
| `pbrs-0.2.4.crate` | `e019a9b56af63b95de224615ac5d0adca9cab217761b785303895b48d74666ee` |
| `pbrs-grpc-0.1.3.crate` | `09604eaf0ae13cee2b6e653e9845787336f51b36c72a8e788cbe5f1319c7622d` |
| `protobuf-tonic-0.1.3.crate` | `c03ad127d0b68dd93b1fbda9fcd36a29e118e14be6b9ae4f42bb3399174f852f` |

The previous local candidate `ded7b60` remains available with its archived
digests. [Previous local rehearsal](https://github.com/mingley/pure-protobuf/blob/c952272e4878541027c279e0a6845b0cd8f5083b/docs/release-readiness.md#candidate-versions)

For a candidate on current main, use a clean checkout of the intended
commit, put protoc on PATH and cache its Cargo dependencies. Run the live
compatibility check, package the crates, then run the isolated applications.

```sh
CARGO_NET_OFFLINE=true cargo test --locked -p pbrs --test codegen_compat test_live_cross_version_stubs_and_unimplemented_behavior -- --exact
archive_target=$(mktemp -d)
CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$archive_target" DRY_RUN=1 ./scripts/publish-crates.sh
PBRS_PACKAGE_ARCHIVE_DIR="$archive_target/package" CARGO_NET_OFFLINE=true cargo test --locked -p pbrs --test package_consumer
```

The package-consumer test runs applications against the three archives in
`PBRS_PACKAGE_ARCHIVE_DIR`. With the variable unset it builds its own
workspace packages. Cargo can generate different adapter lockfiles in those
two packaging modes. Use the rehearsal's archive directory to exercise the
files selected for publication and retain their SHA-256 digests.

| Rehearsal archive | Local SHA-256 verified against GitHub's build provenance |
| --- | --- |
| `pbrs-0.2.4.crate` | `d48cac237f805fc5a0e54e161683b225c39805491d75c22fdfc083f5073cf5ba` |
| `pbrs-grpc-0.1.3.crate` | `1ba7890f9718ccf86c8ed989404428f4c165b26db91668992141639332e19668` |
| `protobuf-tonic-0.1.3.crate` | `7807813d883e79bdd6b0280e9813608062cdea9d0ba9cafd3cd8734476ef4e65` |

The five-subject attestation also covers the release context
(`99d2e6a5eeee20e5eb14d88871b06b3d0e5f2e185fca6d2b7afe954730c86ef9`)
and CycloneDX SBOM
(`3d0a8e04b19b71faaa04828f5cc073213df1b0abbf9cec8c42015f64dac36f97`).
The context reconstructed from the packaging job matched its signed digest.
GitHub lists the 2,490,094-byte ZIP at
`79fa93a5874580bd19a72eef01f78ad5ff2427725ffc965bef6b85266412951a`.
The verification environment's download proxy returned HTTP 403. Independent
inspection of the ZIP bytes and SBOM contents remains open.
[Rehearsal artifact](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/artifacts/16072369201) ·
[Download and verify](RELEASE.md#provenance-rehearsal-and-verification)

## Published versions

### December 10, 2026 · v0.2.4

The [Release workflow](https://github.com/mingley/pure-protobuf/actions/runs/48477112514)
passed on [`065dea4`](https://github.com/mingley/pure-protobuf/tree/065dea442747afacab6c224c8f9ac1977c3082e1).
All three downloaded archives matched their crates.io checksums.
Compared with the [local rehearsal](#december-10-local-rehearsal), only
the two adapters' `Cargo.lock` files changed. They now reference the
registry source and checksum for `pbrs`.
[Release notes](../CHANGELOG.md#release-0-2-4)

| Published crate | SHA-256 |
| --- | --- |
| [pbrs 0.2.4](https://crates.io/crates/pbrs/0.2.4) | `ceb3d58d1e61f5716ab9e71c4798f5660848b6644d767648c496aae64350c5f3` |
| [pbrs-grpc 0.1.3](https://crates.io/crates/pbrs-grpc/0.1.3) | `0d414687f6bcefe418f7fcc0af67e58ba57b5039e0fbddd415ecae90abf9041c` |
| [protobuf-tonic 0.1.3](https://crates.io/crates/protobuf-tonic/0.1.3) | `5aa1da123ee697e1a637f017e86c8c08977239e068e1855bf300e5290a192750` |

### December 4, 2026 · v0.2.3

On December 4, 2026 the signed `v0.2.3` tag published all three crates
from `f1677ea6871bc92dea40b3c746403e15a152db57`. GitHub verifies the
annotated tag signature. The tag-triggered release workflow passed all 14
required CI jobs, selected that commit and completed publication. Its release
context records `publish`, `refs/tags/v0.2.3` and successful reusable CI.
[GitHub Release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.3) ·
[Tag verification](https://api.github.com/repos/mingley/pure-protobuf/git/tags/33681929a885ec4cbcae8b8a91361073a8df50eb) ·
[Publisher](https://github.com/mingley/pure-protobuf/actions/runs/47236943033) ·
[Published changes](../CHANGELOG.md#release-0-2-3)

| Published crate | SHA-256 of the crates.io and GitHub Release archive |
| --- | --- |
| [`pbrs 0.2.3`](https://crates.io/crates/pbrs/0.2.3) | `2cc3a24b1768ff6e6bbd8de9b7ed4815eef7a18fd77e443545817151b390d68f` |
| [`pbrs-grpc 0.1.2`](https://crates.io/crates/pbrs-grpc/0.1.2) | `0950c8e817d3a06b12c82fb6fc772ff77645d6d474bef9b06e5b50b894698ac0` |
| [`protobuf-tonic 0.1.2`](https://crates.io/crates/protobuf-tonic/0.1.2) | `216649fe2bd6f824c116020fafe6c3e9fbcab4add8940fe4b999aacd66a6e83c` |

A registry readback on December 7 confirmed all three versions were available,
matched the GitHub Release assets byte for byte, and recorded the signed
tag's commit in each archive's `.cargo_vcs_info.json`. GitHub CLI verified
build provenance for the three archives, the CycloneDX 1.6 SBOM and the
release context against the source SHA, tag ref, release workflow and
GitHub-hosted runner identity.
[Release assets](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.3) ·
[Release context](https://github.com/mingley/pure-protobuf/releases/download/v0.2.3/release-context.json)

### December 3 rehearsal

Release rehearsal `47180796474`, attempt 1, ran the same 14 required CI jobs
and packaged the three crates from `f1677ea`. All 16 jobs passed. Its context
records `dry-run` and an empty tag. The core archive matched the subsequent
registry upload. Both adapter archives had different published digests.
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/47180796474) ·
[Packaging job](https://github.com/mingley/pure-protobuf/actions/runs/47180796474/job/144553793867)

| Rehearsal archive | SHA-256 verified against rehearsal build provenance |
| --- | --- |
| `pbrs-0.2.3.crate` | `2cc3a24b1768ff6e6bbd8de9b7ed4815eef7a18fd77e443545817151b390d68f` |
| `pbrs-grpc-0.1.2.crate` | `504bd32b8c9c9575f3fa0242b3d2e81597ed9fc19b9ef5990e2ab03248d53802` |
| `protobuf-tonic-0.1.2.crate` | `72cd95278becf532e52f20f95ae32be15eeee121eb1b4a62f02428d674fb9102` |

An independent local rehearsal produced these same three digests. A fresh
offline application consumed all three unpacked archives, and 448 original
package members matched the candidate source. The same GitHub-signed statement
covers the release context and the CycloneDX SBOM. The context digest matched
an independent reconstruction from the source and run identity. The verifier's
network denied access to the ZIP download host, so the SBOM contents and
outer ZIP digest were not independently checked. GitHub reports the ZIP
at 2,487,249 bytes with SHA-256
`84bfb8fe7a0828dc168fbcaa45748f811b7419a44c2baabea2b596f0e1d817f2`.
[Rehearsal artifact](https://github.com/mingley/pure-protobuf/actions/runs/47180796474/artifacts/15768555807) ·
[Download and verify the five files](RELEASE.md#provenance-rehearsal-and-verification)

The full Linux suite passed the fresh offline cross-version gRPC consumer that
had failed on `68240a6`. The regression exercises generated clients and servers.
The candidate raises the minimum `pin-project-lite` to 0.2.19 and updates the
affected lockfiles. Isolated package consumers, API semver, official Go and
C++ interoperability, protobuf conformance, macOS onboarding, and stable and
Rust 1.85 i686 checks also passed.
[Linux workspace tests](https://github.com/mingley/pure-protobuf/actions/runs/47180796474/job/144519207982) ·
[Package consumers](https://github.com/mingley/pure-protobuf/actions/runs/47180796474/job/144519208036) ·
[Interop coverage](parity.md) ·
[Quick checks](https://github.com/mingley/pure-protobuf/actions/runs/47179497910)

To reproduce the consumer checks, use the candidate checkout with protoc on
PATH and Cargo's dependencies cached.

```sh
cargo test --locked -p pbrs --test codegen_compat test_live_cross_version_stubs_and_unimplemented_behavior -- --exact
cargo test --locked -p pbrs --test package_consumer
DRY_RUN=1 ./scripts/publish-crates.sh
```

On the earlier `68240a6` attempt the changelog anchor passed validation, but
a fresh offline consumer could not resolve the yanked 0.2.17 dependency.
Twelve of fourteen jobs passed. The Linux suite failed and macOS was canceled.
[Earlier CI](https://github.com/mingley/pure-protobuf/actions/runs/47170291651) ·
[Earlier Linux failure](https://github.com/mingley/pure-protobuf/actions/runs/47170291651/job/144481458423)

### Previous release (v0.2.2)

| Crate | Version | Scope |
| --- | --- | --- |
| `pbrs` | `0.2.2` | Protobuf runtime and generator |
| `pbrs-grpc` | `0.1.1` | Native gRPC client and server |
| `protobuf-tonic` | `0.1.1` | Tonic adapter |

The signed `v0.2.2` tag points to `7ff91e36`. The publisher passed all
14 required jobs and uploaded these three versions. Both adapters use
`pbrs 0.2.2` at build time and runtime.
[Release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.2) ·
[Publisher](https://github.com/mingley/pure-protobuf/actions/runs/44676649564) ·
[pbrs](https://crates.io/crates/pbrs/0.2.2) ·
[pbrs-grpc](https://crates.io/crates/pbrs-grpc/0.1.1) ·
[protobuf-tonic](https://crates.io/crates/protobuf-tonic/0.1.1)

A separate verifier downloaded all three packages from crates.io and checked
the registry digests, source commit and byte-for-byte agreement with the
GitHub release assets. It verified provenance for the three archives, the
CycloneDX SBOM and the release context.
[Registry and provenance verification](https://github.com/mingley/pure-protobuf/actions/runs/44681293242/artifacts/14604830822)

A clean Rust 1.100.0 consumer pinned all three registry versions, generated
bindings, round-tripped a message and ran a native gRPC call. A Tonic HTTP/2
client using `ProtobufCodec` called the same native server. The artifact
contains its lockfile, source and commands.
[Published consumer](https://github.com/mingley/pure-protobuf/actions/runs/44681190597/artifacts/14604232598)

The rehearsal on the tagged source compared 444 package members with committed
source and verified all five provenance subjects. The sustained campaigns in
the checklist below apply to profile promotion.
[Exact-source CI](https://github.com/mingley/pure-protobuf/actions/runs/44670285602) ·
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/44676462608/artifacts/14601978848) ·
[Readback](https://github.com/mingley/pure-protobuf/actions/runs/44676716107/artifacts/14602483255)

### Earlier rehearsals

Earlier candidate rehearsals on
[`65b81bf8`](https://github.com/mingley/pure-protobuf/commit/65b81bf818f6437196bbe28bd2d8eb56139f43b8)
([CI](https://github.com/mingley/pure-protobuf/actions/runs/44618528084) ·
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/44628944680) ·
[Readback](https://github.com/mingley/pure-protobuf/actions/runs/44675958284/artifacts/14601847821)),
[`f0c6259`](https://github.com/mingley/pure-protobuf/commit/f0c6259fc238aed4edc489d5bb3cb0b72f885095)
([CI](https://github.com/mingley/pure-protobuf/actions/runs/44417357682) ·
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/44422977147) ·
[Readback](https://github.com/mingley/pure-protobuf/actions/runs/44609908929/artifacts/14572167567))
and
[`9061b8ee`](https://github.com/mingley/pure-protobuf/commit/9061b8ee0a75d32acb19ebf7090e4a95660012db)
([CI](https://github.com/mingley/pure-protobuf/actions/runs/44054498527) ·
[Rehearsal](https://github.com/mingley/pure-protobuf/actions/runs/44061426285) ·
[Readback](https://github.com/mingley/pure-protobuf/actions/runs/44061879051))
also passed all 14 required CI jobs and 444-member readback checks.

At [`d02cf609`](https://github.com/mingley/pure-protobuf/commit/d02cf609ac1b0ccd142fad7790b1d6bc2416936c),
the [hosted dry run](https://github.com/mingley/pure-protobuf/actions/runs/42882110957)
packaged all three crates after its [exact-source CI](https://github.com/mingley/pure-protobuf/actions/runs/42873027919)
passed, and an [independent readback](https://github.com/mingley/pure-protobuf/actions/runs/42882645797)
checked the manifests, selected source files, CycloneDX SBOM, dry-run CI
context, and all five attestations ([artifact](https://github.com/mingley/pure-protobuf/actions/runs/42882110957/artifacts/13794203208),
ZIP SHA-256 `a1d78ef5a8c65dbd66f34bdf0eaf18784068df347045801f3ebaebd66dd1ebc7`,
retained until February 8, 2027). Earlier rehearsals on
[`9acfc0b6`](https://github.com/mingley/pure-protobuf/actions/runs/42817437789)
([readback](https://github.com/mingley/pure-protobuf/actions/runs/42863449492)),
[`cab0e580`](https://github.com/mingley/pure-protobuf/actions/runs/42805278973)
([readback](https://github.com/mingley/pure-protobuf/actions/runs/42805764438)),
[`5ff80d57`](https://github.com/mingley/pure-protobuf/actions/runs/42794817426),
and [`5fe70efd`](https://github.com/mingley/pure-protobuf/actions/runs/42773096505)
remain retained; tagged publication always re-verifies exact-SHA required CI on
the tagged commit.

Prior to `0.1.0` and the older `0.1.0-alpha.3` preview, a November 10, 2026
[registry check](https://github.com/mingley/pure-protobuf/actions/runs/42863659596)
and [published-package smoke check](https://github.com/mingley/pure-protobuf/actions/runs/42863675030)
verified the older published `pbrs` `0.2.0` and `pbrs-grpc` `0.1.0-alpha.2`
packages on x86-64 Linux with Rust 1.85.0
([lockfile](https://github.com/mingley/pure-protobuf/actions/runs/42863675030/artifacts/13786960624))
and 1.99.1
([lockfile](https://github.com/mingley/pure-protobuf/actions/runs/42863675030/artifacts/13785613505)).

## Release checklist

1. **Freeze the supported profiles and known gaps.** Core has no transport
   requirement. Bounded native deployments may use external discovery and load
   balancing; dynamic endpoint and retry claims have additional gates. The
   tonic adapter needs its own interoperability evidence.
2. **Complete sustained qualification (for production promotion).** Apply
   [GR-11](ROADMAP.md#gr-11-promote-narrowly-then-stabilize-the-public-api):
   24-hour qualification, a 7-day controlled soak, two independent adopter
   workloads, rollback triggers, and a rollback rehearsal. Meet the applicable
   [QG-06 and QG-08 requirements](plan/world-class/tasks.json), including finite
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
5. **Rehearse the final packages and provenance.** Verify all three archives,
   the SBOM, `release-context.json`, its CI authority, and the
   [artifact attestations](RELEASE.md#provenance-rehearsal-and-verification).
   Local packaging does not replace hosted rehearsal. Recorded checks in
   [status](status.md) apply to the source revisions they name.
6. **Publish through the sole release workflow.** Confirm Trusted Publisher
   settings separately for all three crates. Follow
   [cutting a release](RELEASE.md#cutting-a-release) with an annotated signed
   tag that GitHub marks verified and whose version matches a manifest.
7. **Verify all three uploads.** Confirm each new crates.io version and the
   release artifacts identify the qualified source. Follow
   [same-tag recovery](RELEASE.md#recovery) after a partial upload.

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

## Native transport memory

The configured `ByteBudgetTracker` limit applies to charged bytes. A
successful native send can release its charge after HTTP/2 queues data, before
the data is written or freed. Native receive buffers are not charged, and a
zero charge does not mean the transport has no retained buffers. See
[resource budgets](resource-budgets.md) for the accounting scope.

On the tagged source `7ff91e36`, a release-mode preview completed 187 cycles
in 601.31 seconds. It exercised overload, cancellation, recovery and shutdown
with plaintext and TLS, each with identity and gzip. The process had a 1 GiB
address-space limit and 128 file descriptors. An independent validator
reported zero failures. This ten-minute run recorded `qualified=false`.
[Resource campaign](https://github.com/mingley/pure-protobuf/actions/runs/44677403612/artifacts/14603382170) ·
[Validated report](https://github.com/mingley/pure-protobuf/actions/runs/44678906016/artifacts/14603991598)

A [one-hour release-mode preview](https://github.com/mingley/pure-protobuf/actions/runs/42872166447)
on source `d02cf609` completed 1,117 cycles in 3,601.6 seconds (3,600
requested). The shared-host run covered loopback plaintext and TLS with
identity and gzip, up to two active RPCs, 8 MiB client and server byte trackers,
and a 2 MiB message limit. The process had a 1 GiB address-space limit and a
limit of 128 file descriptors. Fault recovery used a separate warmed
plaintext connection to the same server.

The smoke validator passed, but `qualified=false` and the 24-hour soak was
not run. An [independent readback](https://github.com/mingley/pure-protobuf/actions/runs/42884127798)
checked the source and archive digest and reran the validator. The
[retained artifact](https://github.com/mingley/pure-protobuf/actions/runs/42872166447/artifacts/13793279919)
has ZIP SHA-256 `9a6da2696c880f349e7153eb7a6b55c1d1ba1fa47aed2c0071f292654a5d15ee`
and expires February 8, 2027. Independent endpoint attribution, allocator
high-water, kernel socket memory, TLS reset/GOAWAY injection, dedicated-host
performance and other release gates were not covered. This preview does not
establish a memory bound or release qualification.

A 600-second release-mode run on `f0c6259f` passed the campaign validator
on Rust 1.100.0. It exercised overload, cancellation, recovery and shutdown
with plaintext and TLS, identity and gzip, and finite process limits.
The hosted result remains `qualified=false`.
[Campaign artifact](https://github.com/mingley/pure-protobuf/actions/runs/44610415551/artifacts/14573366608)

An [earlier 600-second preview](https://github.com/mingley/pure-protobuf/actions/runs/42803320936)
on source `cab0e580` completed 186 cycles in 601.3 seconds. Its
[independent readback](https://github.com/mingley/pure-protobuf/actions/runs/42805486784)
and [artifact](https://github.com/mingley/pure-protobuf/actions/runs/42803320936/artifacts/13758136824)
retain that unqualified result. An
[earlier 120-second preview](https://github.com/mingley/pure-protobuf/actions/runs/42771958343)
ran on source `5fe70efd`.

A strict aggregate transport-memory bound has not been established for the
native transport. Before claiming one, define its full scope and account for
the retained lifetime of receive buffers, queued and in-flight HTTP/2 data,
shared backing allocations, and relevant connection and stream state. Validate
the bound and recovery on the final source under concurrent slow readers and
writers, queue saturation, cancellation, reset, and shutdown. Retain evidence
under the existing [QG-06](plan/world-class/tasks.json) and
[GR-11](ROADMAP.md#gr-11-promote-narrowly-then-stabilize-the-public-api) gates.
The core protobuf profile has no transport requirement; the profile-specific
gates in the checklist remain in effect.

A [source-pinned witness](status.md#messaging-and-protocol-limits) on 713038c7
showed that the default client budget rejected the 104th parked 9-byte
response. Default clients now have a bounded reserve of up to 1,024 queued
small responses per connection, one per stream. Tests on 3cfc1311 covered
bursts through 1,024, the 1,127/1,128 frame boundary, and 1,024 parked
responses after a Channel redial. An explicit client DATA budget disables
the reserve.

Queued and discarded non-final small DATA still share the configured budget.
Successful reads can credit previous discarded charges in overhead units, but
a saturated budget can reject a new frame before any read. Repeated late final
DATA after a local reset is not charged, and untracked DATA above the local
GOAWAY cutoff bypasses these framing counters. The finite witnesses do not
establish a rate, lifetime-frame or total-memory bound. Validate the final
release source and retain its evidence.

## Retry and binary-log claims

Native unary hedges commit on ordinary response headers and cancel sibling attempts.
A malformed or repeated retry pushback value stops further retries. A client can
opt into replacing unresponsive attempts with an empty status list and
`perAttemptRecvTimeout`. Request-stream retries still need bounded replay and a
commitment test before a second upload. [Retry contract](retry-contract.md) ·
[Timeout-only configuration across SDKs](evidence/grpc-a6-timeout-only-20261207/README.md) ·
[Upload replay across SDKs](evidence/grpc-a6-closed-upload-replay-20261207/README.md)

Binary logging records peer rejection trailers and distinguishes peer
`CANCELLED` from local cancellation. It preserves received `grpc-trace-bin` in
request headers, response headers and trailers. The earlier `72962a5` candidate
caps ordinary values individually. The `da138ab` candidate charges whole key/value pairs
to one budget per header or trailer and records the native client's connected
TCP peer on its first incoming event. Balanced and CONNECT tests check the
actual socket address. On current main, [sequential retries](evidence/grpc-a16-retry-20261212/README.md)
and [unary hedges](evidence/grpc-a16-hedge-20261212/README.md) log one
logical request and the selected response in the tested cases.
An earlier terminal result can bypass a queued sender failure. Unary
cancellation logging starts after local validation and admission. Qualify
these cases on the intended release source before
claiming full A6 or A16 coverage. [gRFC coverage](grfc.md) ·
[Wire capture with grpcio](evidence/grpc-a16-trace-peer-20261207/README.md) ·
[Native cancellation and rejection tests](../pbrs-grpc/tests/binlog.rs)

## Performance claims

Production promotion needs a benchmark baseline; benchmark victory is not a
GR-11 requirement. Speed claims also need the [benchmark contract](benchmark-contract.md),
named workloads and retained wins, losses and uncertainty. A green perf
workflow validates its configured checks; it does not establish overall
performance leadership. Start with the [results](benchmarks.md) and
[benchmark commands](benchmarks/running.md).
