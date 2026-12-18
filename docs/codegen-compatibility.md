# Codegen Compatibility: Upstream Rust Shared Consumers

`pbrs` tests its own messages and Google's `protoc --rust_out` output
separately. The experimental compatibility runtime requires a
[build step to prepare proxy lifetimes](upb.md#prepare-google-generated-bindings).
The upstream consumer tests run unchanged.

At audited commit `37683917`, the
[compatibility CI run](https://github.com/mingley/pure-protobuf/actions/runs/36594563929)
failed `test_map_int32_enum`: the raw map reported one entry but iteration
returned none. The run stopped in the first suite (34 passed, 1 failed).
The [enum-map repair](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/shared-map-recovery.md) and
[closed-enum follow-up](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/closed-enum-recovery.md) subsequently passed
all 233 original tests, with ordinary and Miri runs recorded at their source revisions.

---

## 1. Architecture: Kernel Layer vs Application Trait Layer

Google's Rust Protocol Buffers stack has two practical layers:

| Layer | What it contains | What `pbrs` does |
|---|---|---|
| Application trait layer (`rust/test/shared`) | `Parse`, `Serialize`, `Clear`, `as_view()`, `as_mut()`, `proto!`, `ProtoStr`, `ProtoBytes`, `RepeatedView`, `Mut<'a, T>`, and `View<'a, T>` | Implements these traits for generated messages. |
| Kernel layer (`rust/upb`) | C `upb` allocation, arenas, raw pointers, MiniTables, and internal struct offsets | Provides a separate compatibility runtime and MiniTable implementation. |

```text
+-------------------------------------------------------------------------+
|                  Application Layer (rust/test/shared)                   |
|   Traits: Parse, Serialize, Clear, as_view(), as_mut(), proto! macro   |
|   Types:  ProtoStr, ProtoBytes, RepeatedView, Mut<'a, T>, View<'a, T>    |
+-------------------------------------------------------------------------+
                                    |
          +-------------------------+-------------------------+
          |                                                   |
          v                                                   v
+-------------------------------+             +-------------------------------+
|      Google upb Kernel        |             |     pure-protobuf (pbrs)      |
|         (rust/upb)            |             |        (src/lib.rs)           |
+-------------------------------+             +-------------------------------+
| - C library FFI (links=upb)   |             | - pbrs runtime                |
| - upb_Arena allocations       |             | - Standard Rust allocations   |
| - Raw C struct offsets        |             | - Struct field & slot layout  |
| - MiniTable FFI decode/encode |             | - Stand-in MiniTable runtime  |
| - Arena-fusing memory model   |             | - RAII / Drop memory safety   |
+-------------------------------+             +-------------------------------+
```

### The Kernel Layer (`rust/upb`)

Upstream Google protobuf uses `kernel=upb` by default in open source. That kernel is backed by the `upb` C library, and the Rust binding is a thin foreign function interface (FFI) wrapper:

- Messages use `OwnedMessageInner { ptr: *mut c_void, arena: Arena }`.
- Decode and encode call C FFI (`upb_Decode`, `upb_Encode`) with raw `upb_MiniTable` pointers.
- Submessages and repeated fields borrow memory directly from the parent message's C arena.
- Tests in `rust/test/upb/` assert C arena lifetimes, arena fusing (`upb_Arena_Fuse`), pointer arithmetic, and internal C struct offsets.

### The Application Trait Layer (`rust/test/shared`)

The shared tests describe what user-facing Rust code consumes:

- Message traits: `Parse`, `Serialize`, `Clear`, and `Default`.
- Field accessors: singular scalars, optional fields, repeated fields, map fields, and oneof enums.
- Proxied views and mutators: `as_view()`, `as_mut()`, `into_view()`, `into_mut()`, `View<'a, T>`, and `Mut<'a, T>`.
- String and bytes wrappers: `ProtoStr`, `ProtoBytes`, and `ProtoString`.
- The `proto!` macro domain-specific language (DSL) for declarative message construction.

### pure-protobuf's Approach

The compatibility runtime supplies three pieces for Google's Rust bindings.

1. **Runtime remapping.** Consumers can expose the runtime under `protobuf` with `extern crate pbrs as protobuf;` and the `grpc_remap/protobuf-shim` crate.
2. **MiniTable stand-in (`src/runtime.rs`).** `pbrs` emits and links the `MiniTable` symbols expected by `protoc --rust_out kernel=upb` generated code. Decode and encode then route to the pbrs parser and serializer.
3. **Rust ownership.** The compatibility runtime uses Rust-owned storage and an arena stand-in. It removes the C compilation dependency, but still contains unsafe pointer and lifetime operations with their own proof obligations; see [unsafe-invariants.md](unsafe-invariants.md).

---

## 2. Historical shared-consumer baseline

The original baseline ran 19 suites from Google's `rust/test/shared` against
`protoc --rust_out kernel=upb` output, with 233 tests passing. Each file under
`rust_out_shared/tests/` is a separate Cargo integration test crate.
The inventory below describes that baseline's coverage. The recovery records
above include the later fixes and reruns.

| Crate / Test Suite | Tests | Covered Behavior |
|---|:---:|---|
| `accessors_map_test` | 35 | Map fields across all scalar key types (`int32`, `int64`, `sint32`, `sint64`, `uint32`, `uint64`, `fixed32`, `fixed64`, `sfixed32`, `sfixed64`, `bool`, `string`), scalar/message/enum values, `collect_as_hashmap`, clearing, and map mutations. |
| `accessors_proto3_test` | 16 | Proto3 singular scalars with default-instance semantics, oneofs, submessage clearing, submessage setters, and string/bytes accessors. |
| `accessors_repeated_test` | 29 | Repeated scalars, repeated messages, repeated strings, repeated bytes, `ExactSizeIterator` implementations, `push_default`, submessage drops, and setters. |
| `accessors_test` | 50 | Proto2 accessors with custom and default values, optional fields, oneof fields, submessage mut accessors, groups, `to_owned()`, and clone semantics. |
| `bad_names_test` | 5 | Field and message names that conflict with Rust keywords (`type`, `match`, `fn`, `struct`), name mangling, accessor collisions, and `proto!` macro compatibility. |
| `child_parent_test` | 3 | Nested cross-file parent/child relationships, serialization roundtrips, and canonical type identities. |
| `edition2023_test` | 3 | Protocol Buffers Edition 2023 features, string_view accessor semantics, and repeated string_view operations. |
| `enum_test` | 17 | Open and closed enum semantics, non-exhaustive match ergonomics, enum aliases, debug string representations, and conversion failure error traits. |
| `fields_with_imported_types_test` | 3 | Message fields referencing types imported from external proto definitions. |
| `import_public_test` | 1 | `import public` transitive re-exporting of imported types. |
| `message_copy_merge_test` | 8 | `copy_from`, `merge_from`, and `take_from` operations on empty and populated messages, submessages, and repeated collections. |
| `message_generics_test` | 7 | Generic functions operating polymorphically over `as_view()`, `into_view()`, `as_mut()`, and `into_mut()`. |
| `nested_types_test` | 2 | Deeply nested message and enum type definitions and scoping. |
| `package_test` | 2 | Protobuf package namespaces mapped to nested Rust modules for messages and enums. |
| `proto_macro_test` | 9 | The `proto!` macro DSL constructing complex nested messages, maps, repeated items, recursive structures, and spread syntax. |
| `serialization_test` | 30 | Wire format serialization/deserialization across Proto2, Proto3, and Edition 2023; zero-length message handling; required field enforcement; byte size calculation; and roundtripping of packed floats and fixed integers. |
| `simple_nested_test` | 8 | Recursive message structures, deeply nested views and mutators, view lifetime ergonomics, and recursive maps. |
| `threading_test` | 2 | Concurrency validation: sending `Mut` scoped across threads and sending owned messages wrapped in `Arc`. |
| `utf8_test` | 3 | UTF-8 enforcement and validation rules across Proto2 and Proto3 string fields. |
| **Total** | **233** | **0 Failures (100% Pass Rate)** |

---

## 3. Distinguishing Original Shared Consumers from Locally Ported Tests

The repository has two test lanes for shared behavior. They answer different questions:

| Test lane | Uses | What it proves | Command |
|---|---|---|---|
| Original shared consumers (`rust_out_shared/`) | Google's official generator: `protoc --rust_out=... --rust_opt=experimental-codegen=enabled,kernel=upb` | External code compiled by Google's compiler can run on top of `pbrs` without modification. The verbatim Google `rust/test/shared/*.rs` tests link through `extern crate pbrs as protobuf;`. | `./scripts/test-rust-out-shared.sh` |
| Locally ported behavioral suite (`tests/google_shared.rs`) | `pure-protobuf`'s native compiler plugin: `protoc-gen-pbrs` | `pbrs` generated types follow the same application behavior without requiring the `googletest` crate or C-style MiniTable symbols. The suite contains 38 in-tree integration tests. | `cargo test --test google_shared` |

---

## 4. Why C and Arena Internals (`rust/test/upb/`) are Excluded

Google's repository also contains tests under `rust/test/upb/` and `upb/test/`. `pure-protobuf` intentionally excludes them because they check implementation details of the C kernel, not the Rust application API.

1. **Different memory architecture.**
   - `upb` allocates all messages on a C arena (`upb_Arena`). Dropping an inner message is a no-op; memory is freed only when the root arena is destroyed.
   - `pure-protobuf` uses standard Rust ownership (`Drop`, `Vec`, `Box`). Allocations are freed deterministically through RAII.
   - `rust/test/upb/` asserts raw C arena fusing (`upb_Arena_Fuse`), raw C FFI pointer offsets, C MiniTable layout packing, and `OwnedMessageInner` C struct internals. Those tests depend on upb-specific layouts and arena behavior.

2. **Runtime-specific safety tests.**
   - The upb tests verify raw pointer safety, memory corruption edge cases during arena resizing, and FFI boundary contracts.
   - `pure-protobuf` is implemented in Rust, with localized audited `unsafe` blocks documented by strict `SAFETY` comments. Tests for the compatibility runtime are listed in [unsafe invariants](unsafe-invariants.md).

---

## 5. Documented Exclusions and Skipped Files

These files from `vendor/google/rust-tests/shared/` are explicitly excluded. Each row keeps the owner, rationale, and applicable task where one exists.

| Excluded File | Owner | Technical Reason | Applicable Task |
|---|---|---|---|
| `ctype_cord_test.rs` | Kernel | Tests Google's internal C++ `Cord` string type (`ctype=CORD`). Cord is a C++ rope data structure specific to Google's internal C++ runtime; it is not part of the standard protobuf wire specification. Pure-protobuf handles cord fields as standard `ProtoString` / `ProtoBytes`. | N/A (Standard wire format used) |
| `gtest_matchers_test.rs` | Test Infra | Upstream integration with `protobuf_gtest_matchers`, an internal C++ googletest matcher library. It does not test application runtime traits. | N/A (Googletest Rust assertions used) |
| `no_internal_access_test.rs` | Kernel | Asserts `protobuf::__internal == ()`. In `pbrs`, `__internal` is a module exposing sealed traits (`SealedInternal`, `Private`) required by generated code to interface with runtime internals while preventing arbitrary caller access. | N/A (Sealed trait design intentional) |
| `package_disambiguation_test.rs` | Upstream | Empty test stub in the pinned v35.1 Google release; it contains no test functions. | N/A (No tests present) |
| `extensions_test.rs` | Codegen | License-only stub at the pinned v35.1 release, with no runnable cases. The Edition 2024 extension schema is checked separately; typed accessor support remains incomplete. | `CG-14b` and `UK-08` track implementation, not a pass for this empty file. |
| `edition2023 str_view cpp VIEW` | Codegen | Tests C++-specific `pb.cpp.string_type=VIEW`, which generates `std::string_view` in C++. In pure-protobuf, views are provided through `as_view()` returning `ProtoStr`. | N/A (C++ specific feature) |
| `proto! #[cfg(bzl)]` qualified paths | Build Tooling | Tests Bazel-specific package path qualification (`::crate::Type`). This is not applicable in Cargo workspace environments. | N/A (Bazel specific) |

---

## 6. Continuous Verification

### Local execution

```bash
./scripts/build-pinned-protoc.sh
PROTOC="$PWD/target/pinned-protoc-build/protoc" ./scripts/test-rust-out-shared.sh
```

The first command verifies the upstream source SHA and reuses the cached CMake compiler when available. The runner requires that compiler's pinned version and built-in `--rust_out`; Ubuntu's `protobuf-compiler` 3.21 has neither.

The script:

- runs `cargo test` across 19 upstream suites plus the local `arena_recursion` regression suite, using `--offline` where appropriate;
- validates `grpc_remap/protobuf-shim`;
- requires every expected suite to run a nonempty passing test set, rejecting missing, renamed, unexpected or duplicate suites;
- derives exact pins at run time: protoc `vendor/google/PIN` @ `vendor/google/SHA`, generator flags `--rust_opt=experimental-codegen=enabled,kernel=upb`, the `pbrs` version from the root `Cargo.toml`, and the repo SHA with a dirty-worktree marker when needed;
- reports per-crate results;
- prints every exclusion with owner, reason, and task;
- uses one shared inventory for local files, pinned upstream sources and executed Cargo suite names: 19 upstream files, one local regression file and five documented upstream exclusions. Local regressions do not need a fictitious upstream source.

### Automated CI workflow

`.github/workflows/compatibility.yml` runs weekly on Sunday at 04:00 UTC and on manual `workflow_dispatch`.

It:

- builds or restores the pinned protoc with built-in Rust output before running `./scripts/test-rust-out-shared.sh` across all 20 suites (19 upstream and one local regression), including the scheduled Miri lane's shared-consumer subset;
- verifies upstream pin integrity (`vendor/google/PIN`, `vendor/google/SHA`);
- verifies proto schema and shared test source drift against the upstream pin;
- runs committed output and stub flavour drift checks;
- reports any new upstream release tags as non-blocking advisory notices.

---

## 7. Generated-Code and Runtime Evolution Matrix

`pure-protobuf` sets explicit compatibility boundaries across generated code versions, schema revisions, and runtime kernels:

| Combination | Status | Guarantee and behavior |
|---|:---:|---|
| **Old-Generated Code + New Runtime** | **Tested fixtures** | Frozen `protoc-gen-pbrs` consumers are checked against the current runtime. This is a compatibility goal with concrete fixtures, not a guarantee for every historical generator or every future 0.x release. See the [support policy](support-policy.md). |
| **Regenerated Code + Current Runtime** | **Supported** | This is the standard development workflow. Code regenerated by `protoc-gen-pbrs` targets the matching `pbrs` runtime version and can use optimal wire decoders, packed memcpy fast paths, and current stub generators. |
| **New-Generated Code + Old Runtime** | **Unsupported** | The inverse combination is explicitly unsupported. A newer compiler may emit references to newly introduced runtime helpers or performance intrinsics. A specific schema may still compile on an older release. |
| **Google C/upb Kernel ABI (`kernel=upb`)** | **Unsupported** | `pure-protobuf` does not implement raw C FFI struct offsets, `upb_Arena` arena-fusing, or `OwnedMessageInner` C pointers. Upstream C/upb internal ABI compatibility is excluded by design. |
| **crates.io `protobuf` 4.x Direct Linkage** | **Unsupported** | The crates.io `protobuf` 4.x crate is an FFI wrapper around Google's internal C/upb engine. `pure-protobuf` implements the Google v4 application trait specification (`Parse`, `Serialize`, `Clear`, `proto!`), but its crate identity is `pbrs`. Renaming or remapping is supported via `grpc_remap/protobuf-shim`; internal symbols must not be mixed. |

### Troubleshoot a missing runtime helper

If a generated file cannot find `pbrs::rt::capture_unknown_with_depth`
or `pbrs::rt::skip_field_with_number_and_depth`, check the generator
and runtime versions before editing the file.

1. Run `cargo tree -i pbrs` in your application. If Cargo lists multiple
   versions, repeat the command for each one, for example
   `cargo tree -i pbrs@0.2.4`.
2. For `build.rs`, match `pbrs` under `[build-dependencies]` and
   `[dependencies]`. For a standalone `protoc-gen-pbrs`, check which
   binary `protoc` uses. `cargo install --list` shows versions installed
   by Cargo. To match runtime 0.2.4, use
   `cargo install pbrs --version '=0.2.4' --locked --bin protoc-gen-pbrs`.
3. Regenerate the bindings from the original schema or descriptor set
   and run `cargo test` in the application.

The [packed-field example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fallback-20261212/README.md#runtime-versions)
hit both errors on 0.2.0 and ran on 0.2.1 through 0.2.4. Other schemas
can require different helpers. Use a matching pair for supported builds.

---

## 8. Schema Evolution & Wire Invariants (CG-11 Verification)

The tests in `tests/codegen_compat.rs` validate schema evolution across frozen versioned fixtures in `tests/fixtures/codegen-compat/v1/` and `tests/fixtures/codegen-compat/v2/`.

### 8.1 Forward Compatibility: Old Consumer Reading New Wire Data

- **Unknown field preservation.** When a v1 consumer reads wire data containing fields added in v2, such as tags 12, 13, 14, 15, and 16, the unknown fields are captured in `msg.unknown` (`UnknownFields`).
- **Round-trip fidelity.** The v2 reader recovers the added field values in these fixtures. The encoded bytes can change. For example, a v1 reader can accept a [non-minimal field tag](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/bounded-tags-20261212/README.md) or a longer varint for the value 7 and write the shorter encoding. Keep the original bytes when exact forwarding matters.
- **Open enum forward compatibility.** Newly added enum variants in proto3, such as `STATUS_SUSPENDED = 3` and `STATUS_ARCHIVED = 4`, parse into `Status(3)` without error and are preserved across round-trips.
- **Oneof forward compatibility.** Newly added branches in a `oneof`, such as tag 16, are preserved as unknown fields. Older oneof branches remain cleanly unset.

### 8.2 Backward Compatibility: New Consumer Reading Old Wire Data

- **Absence and defaults.** When a v2 consumer reads v1 wire data:
  - missing explicit-presence (`optional`) fields report `has_*() == false` and return default zero or empty values;
  - missing implicit-presence scalars return standard proto3 defaults: `0`, empty string, or empty bytes;
  - missing repeated collections and maps report `.is_empty() == true`.
- **Reserved and retired fields.** Fields present in v1 but retired and declared `reserved` in v2, such as tag 11 `legacy_field`, are stored safely in v2's unknown fields and survive round-trips back to v1.

### 8.3 Presence Semantics & Mutation Invalidation

- **Presence transitions.** Explicit optional fields transition deterministically between set (`has_*() == true`) and cleared (`clear_*()` -> `has_*() == false`).
- **Oneof invariant.** Setting any alternative in a `oneof` immediately clears all sibling alternatives and dirty flags.
- **Cache invalidation.** Generated messages maintain an internal `CachedSize`. Every field mutation (`set_*`, `_mut()`, `clear_*`, `clear()`) invalidates the cached length, so later `compute_size()` and `serialize()` calls reflect the updated payload exactly.

#### Test a runtime upgrade with frozen bindings

If you ship checked-in bindings, test a runtime upgrade with the old
generated files still in place. From the repository root, run the
[frozen consumer test](../tests/codegen_compat.rs) for a packed field.

```sh
cargo test --locked -p pbrs --test codegen_compat frozen_packed_setter
```

The [v1 setter](../tests/fixtures/codegen-compat/v1_generated.rs) replaces
a previously serialized list with `[127, 128]`, clears it with an empty
iterator and appends `16_384`. After each change the test checks the length,
the exact bytes and the values read by [v2](../tests/fixtures/codegen-compat/v2_generated.rs).
In your application, repeat this check with a message you actually store
or send, then regenerate with the matching plugin and run it again.

### 8.4 gRPC Service Stub Evolution (All 4 Call Shapes)

Both native `pbrs-grpc` (kernel) and `protobuf-tonic` (tonic) stub flavours generate consistent, strongly typed client and server stubs for all four canonical gRPC communication patterns:

```text
1. Unary:                   rpc UnaryCall (Req) returns (Resp);
2. Client-Streaming:        rpc ClientStreamCall (stream Req) returns (Resp);
3. Server-Streaming:        rpc ServerStreamCall (Req) returns (stream Resp);
4. Bidirectional-Streaming: rpc BidiStreamCall (stream Req) returns (stream Resp);
```

- **Additive RPC evolution.** Adding new methods in v2, such as `NewUnaryCall` and `NewServerStreamCall`, preserves existing method signatures.
- **Unimplemented fallback.** Service handler traits provide default implementations returning `Status::unimplemented()`. Calling an unhandled or newer method on an older service implementation returns `Code::Unimplemented` safely, without connection teardown or panic.

---

## 9. SemVer and ABI Expectations

### 9.1 Application-Level Compatibility vs Internal C ABI

- **Application trait contract.** `pbrs` targets the Google protobuf v4 application API (`Parse`, `Serialize`, `Clear`, `CopyFrom`, `MergeFrom`, `as_view()`, `as_mut()`, `proto!`). The included tests, documented exclusions, and current failures define the verified surface; the experimental runtime is not yet behaviorally complete.
- **No C/upb ABI leakage.** Code that relies on C arena pointers, `upb_Arena_Fuse`, raw memory offsets, or private upb struct representations is fundamentally incompatible with pure-protobuf's memory-safe, RAII-based architecture.
- **Gencode version assertion.** `pbrs::__internal::assert_compatible_gencode_version(&str)` is currently non-failing. It does not prove compatibility with arbitrary Google releases; pinned generated consumers and release-drift checks must supply that evidence.
