<a id="codegen-compatibility-upstream-rust-shared-consumers"></a>

# Upgrade generated code safely

This page explains which generated files work with which `pbrs` runtime, what
survives a schema change, and how to test both.

The short rule: use the same version of `pbrs` to generate code and to run it.

"Native" bindings come from the [pbrs generator](guides/codegen.md). Bindings
from Google's `protoc --rust_out` use an experimental runtime and need a
[preparation step](upb.md#prepare-google-generated-bindings).

## On this page

- [Match the generator to the runtime](#match-the-generator-to-the-runtime)
- [Fix a missing runtime helper](#troubleshoot-a-missing-runtime-helper)
- [Test an upgrade](#test-an-upgrade)
- [Schema changes that are safe](#schema-changes-covered)
- [Run Google's shared tests](#run-the-shared-rust-tests)
- [Limits of the Rust kernel](#c-kernel-boundaries)

<a id="1-architecture-kernel-layer-vs-application-trait-layer"></a>
<a id="7-generated-code-and-runtime-evolution-matrix"></a>
<a id="9-semver-and-abi-expectations"></a>

<a id="1-match-the-generator-to-the-runtime"></a>

## Match the generator to the runtime

| Bindings | What to check |
| --- | --- |
| Native, regenerated | Use matching build and runtime dependencies. With the standalone plugin, match `protoc-gen-pbrs` to the runtime. |
| Older native bindings | Test your checked-in files before upgrading. The [frozen consumers](../tests/codegen_compat.rs) cover specific combinations. See the [proposed support policy](support-policy.md). |
| Newer native bindings | Upgrade the runtime too. Older releases can lack helpers emitted by a newer generator. |
| Google `kernel=upb` | Use the [pinned consumer tests](#local-execution). The [generated version assertion](../src/internal.rs) accepts any version, so compilation alone gives limited evidence. |

### Troubleshoot a missing runtime helper

If Rust cannot find `pbrs::rt::capture_unknown_with_depth` or
`pbrs::rt::skip_field_with_number_and_depth`, check the tools before
editing generated code.

1. Run `cargo tree -i pbrs` in the application. If multiple versions
   appear, inspect each, for example `cargo tree -i pbrs@0.2.4`.
2. Match `[build-dependencies]` to `[dependencies]` in `Cargo.toml`.
   For the standalone plugin, inspect `command -v protoc-gen-pbrs` and
   `cargo install --list`. To match runtime 0.2.4, use
   `cargo install pbrs --version '=0.2.4' --locked --bin protoc-gen-pbrs`.
3. Regenerate from the schema or descriptor set and run `cargo test`.

The [packed-field example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fallback-20261212/README.md#runtime-versions) hit both errors on 0.2.0 and ran on
0.2.1 through 0.2.4. Other schemas may require different helpers.

<a id="8-schema-evolution--wire-invariants-cg-11-verification"></a>
<a id="8-schema-evolution-wire-invariants-cg-11-verification"></a>

<a id="2-check-a-schema-or-runtime-upgrade"></a>

## Test an upgrade

### With your old generated files

Test a message you store or send, first with your old generated files,
then after regenerating with the matching plugin. In this repository,
run `cargo test --locked -p pbrs --test codegen_compat` for the full
[suite](../tests/codegen_compat.rs), including protoc generation and a local gRPC client and
server. For just the packed setter, run the following from the repository root.

```sh
cargo test --locked -p pbrs --test codegen_compat frozen_packed_setter
```

The [v1 setter](../tests/fixtures/codegen-compat/v1_generated.rs) replaces a serialized list with `[127, 128]`,
clears it with an empty iterator and appends `16_384`. Each step checks
the new length, exact bytes and values read by [v2](../tests/fixtures/codegen-compat/v2_generated.rs).

<a id="test-a-runtime-upgrade-with-frozen-bindings"></a>
<a id="81-forward-compatibility-old-consumer-reading-new-wire-data"></a>
<a id="82-backward-compatibility-new-consumer-reading-old-wire-data"></a>
<a id="83-presence-semantics--mutation-invalidation"></a>
<a id="83-presence-semantics-mutation-invalidation"></a>

### Schema changes covered

The [v1](../tests/fixtures/codegen-compat/v1/compat.proto) and
[v2](../tests/fixtures/codegen-compat/v2/compat.proto) fixtures check
these round trips.

| Change | What survives |
| --- | --- |
| Add fields 12–15 | v1 preserves unknown data for v2. A v2 reader of older input sees defaults, empty collections and absent `optional` fields. |
| Retire `legacy_field` | v2 reserves tag 11. v1 can recover its value after v2 forwards it. |
| Add proto3 enum variants | v1 retains the unknown numbers 3 and 4. |
| Add a oneof case | v1 leaves its known cases unset and forwards tag 16. Choosing a known alternative clears its siblings. |
| Mutate a message | Setting and clearing optionals updates presence. Serialized length follows changes to fields and collections. |
| Split a packed field | Both readers combine runs in order and reject a value truncated at a run boundary. |

For byte-exact forwarding, keep the original bytes. A [non-minimal tag](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/bounded-tags-20261212/README.md)
or varint can become shorter on serialization.

<a id="84-grpc-service-stub-evolution-all-4-call-shapes"></a>

### gRPC service changes

A v1 client calls a v2 `pbrs-grpc` server using unary, client streaming,
server streaming and bidirectional streaming. The v2 service adds
`NewUnaryCall` and `NewServerStreamCall`. A v2 client calling `NewUnaryCall`
on v1 receives `Code::Unimplemented`. Separate generation checks cover
the `protobuf-tonic` codec and disabling stubs.

<a id="the-application-trait-layer-rusttestshared"></a>
<a id="2-historical-shared-consumer-baseline"></a>
<a id="3-distinguishing-original-shared-consumers-from-locally-ported-tests"></a>

<a id="3-run-the-shared-rust-tests"></a>

## Run the shared Rust tests

| Consumers | Coverage |
| --- | --- |
| [Google's suites on each target](../v4_parity/README.md) | The unedited `rust/test/shared` suites plus local cases, run against Google's crate, the pbrs kernel and native bindings. |
| [Native bindings](../tests/google_shared.rs) | 38 local behavior tests via `cargo test --locked -p pbrs --test google_shared`. |
| [Google-generated types](../rust_out_shared) | 239 tests in 21 upstream suites plus 15 local [recursion tests](../rust_out_shared/tests/arena_recursion.rs). See the [verification record](status.md#protobuf-compatibility). |

The shared suites exercise proto2, proto3 and Edition 2023 accessors,
views and mutators, `proto!`, maps, enums, repeated fields, UTF-8, wire
operations, imports, names and threading. [Protocol conformance](upb.md#protobuf-conformance-by-rust-backend)
checks a different set of behaviors.

<a id="pure-protobufs-approach"></a>
<a id="6-continuous-verification"></a>

### Local execution

```bash
./scripts/build-pinned-protoc.sh
PROTOC="$PWD/target/pinned-protoc-build/protoc" ./scripts/test-rust-out-shared.sh
```

The first command verifies the [source revision](../vendor/google/SHA)
and builds or reuses [protoc v35.1](../vendor/google/PIN) with Rust
output. The [consumer build](../rust_out_shared/build.rs) uses
`--rust_opt=experimental-codegen=enabled,kernel=upb` and prepares the
output under `OUT_DIR`. The test harness exposes `pbrs` as `protobuf`.

The [runner](../scripts/test-rust-out-shared.sh) checks the [shim](../grpc_remap/protobuf-shim),
prints the repository revision and records each integration suite.
The [inventory](../scripts/shared_consumer_inventory.py) checks upstream
and local suite names. The runner verifies the [Rust matcher](../vendor/google/rust/gtest_matchers_impl.rs)
and both the Cord and matcher tests byte for byte against the pinned checkout. The [report](../scripts/shared_consumer_report.py)
rejects missing, unexpected, duplicate, empty or failing suites.

The [Cord test](../rust_out_shared/tests/ctype_cord_test.rs) checks
presence and byte access. It uses ordinary Rust bytes. Google's
[`proto_eq` tests](../vendor/google/rust-tests/shared/gtest_matchers_test.rs)
exercise owned messages, mutable proxies and views. The matcher ignores
unknown fields, including those inside child messages. `pbrs::message_eq`
compares retained unknown fields in order.

### Automated CI workflow

Run [compatibility](../.github/workflows/compatibility.yml) manually.
It checks the pin, inventory, generated files and stub choices, runs the
shared suites and uses Miri for selected map, repeated and copy/merge
tests. Newer upstream releases trigger an advisory.

For the earlier `test_map_int32_enum` [failure](https://github.com/mingley/pure-protobuf/actions/runs/36594563929), see the
[map repair](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/shared-map-recovery.md) and [closed-enum checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/closed-enum-recovery.md).

<a id="the-kernel-layer-rustupb"></a>
<a id="4-why-c-and-arena-internals-rusttestupb-are-excluded"></a>
<a id="91-application-level-compatibility-vs-internal-c-abi"></a>

<a id="4-c-kernel-boundaries"></a>

## C kernel boundaries

The [pbrs runtime](../src/runtime.rs) provides Rust-owned storage and
MiniTables for prepared bindings. Consumers can use `Parse`, `Serialize`,
`Clear`, `CopyFrom`, `MergeFrom`, `ProtoStr` and proxy types. Keep
Google's C-backed `protobuf` crate and the pbrs implementation separate.

Google's `rust/test/upb` and `upb/test` suites depend on the C ABI,
including arena fusion, pointer offsets and struct layouts. pbrs excludes
those suites. See the [unsafe invariants](unsafe-invariants.md) for Rust pointer and
lifetime checks.

<a id="5-documented-exclusions-and-skipped-files"></a>

<a id="5-shared-test-exclusions"></a>

## Shared test exclusions

The [inventory](../scripts/shared_consumer_inventory.py) excludes three
files under Google's `rust/test/shared` at v35.1.

| File | Reason |
| --- | --- |
| `no_internal_access_test.rs` | Expects `__internal == ()`. Generated code here uses a module with sealed traits. |
| `package_disambiguation_test.rs` | Contains no test cases. |
| `extensions_test.rs` | Contains no test cases. [Typed extensions](guides/reflection.md#typed-extensions) are tested separately. |

Two more limits apply inside included files. The Edition 2023 `str_view`
tests exercise ordinary Rust strings without the C++ `VIEW` layout.
Cargo skips Bazel-only `#[cfg(bzl)]` paths in `proto!`.

## Next steps

- [Generate code](guides/codegen.md)
- [Check what works today](status.md)
- [Use bindings from Google's generator](upb.md)
