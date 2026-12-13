# Typed varint extensions in generated Rust

GN-15a, 2026-12-13. [Try the example](../../guides/codegen.md#read-and-write-typed-extensions)
to see why presence matters for a `bool` that defaults to `true`.

Source `5c586a669ddfbd5ed826ac2579278d5378347ee8` extends the existing
[GN-15 identifiers](../typed-int32-extensions-20261003.md) to singular
`int64`, `uint32`, `uint64` and `bool`. This is opt-in for native Edition 2024
messages declared in the same file as the extension. The getter scans the
existing unknown fields backwards. It neither indexes nor rewrites them.

## What changed

At `bccbc87ab2141becd0413bfbe96ecdb14d7f8ad7` the actual plugin rejected
each of `i64_extension`, `u32_extension`, `u64_extension` and `bool_extension`
with `only singular int32 is supported` on
[Google's schema](../../../vendor/google/rust/test/extensions.proto).
The new plugin compiled all four alongside `i32_extension`. With `protoc`
35.1, the control outputs compared byte-for-byte equal across revisions.

| Selection | SHA-256 of `rust/test/extensions.rs` |
| --- | --- |
| None | `9ce7fd50936cdfae71ba4903dd57066c0e230c6e8f2a6e849a32edd471155cf0` |
| Only `third_party_protobuf_rust_test.i32_extension` | `465a51514919dc94612abfc274f775c59d61a3ab4d3c040698d6c15f698cc50e` |

Run the following in a clean checkout at either revision. The last four
commands fail on the baseline. The shell loop continues after each failure.

```bash
out=$(mktemp -d)
cargo build --locked --target-dir "$out/target" -p pbrs --bin protoc-gen-pbrs
for name in none i32_extension i64_extension u32_extension u64_extension bool_extension; do
  opts=()
  if [ "$name" != none ]; then
    opts+=("--pbrs_opt=typed_extension=third_party_protobuf_rust_test.$name")
  fi
  if protoc -Ivendor/google rust/test/extensions.proto \
      "--plugin=protoc-gen-pbrs=$out/target/debug/protoc-gen-pbrs" \
      "--pbrs_out=$out" "${opts[@]}"; then
    sha256sum "$out/rust/test/extensions.rs"
  fi
done
```

## Replay the consumer and official peers

Use the checkout containing this record, `protoc` 35.1 on `PATH`, Python
`protobuf==7.35.1` with upb and a populated Cargo cache. From the repo root run

```bash
CARGO_NET_OFFLINE=true python3 -B docs/evidence/typed-varint-extensions-20261213/peers.py
```

[The replay](peers.py) builds and runs the guide with its linked
[request schema](../../guides/typed-extensions/request.proto). It then feeds [the generated Rust consumer](peer.rs) two independently encoded
messages containing `-1`, `i64::MIN`, `u32::MAX`, `u64::MAX` and `true`.
C++ sent tags 1, 11, 12, 13, 16. Deterministic Python upb sent the reverse
order. Each passed through Rust unchanged before editing. Rust cleared tag
1 and explicitly set the other four to zero or false. Both edits produced
`58 00 60 00 68 00 80 01 00`. C++ decoded and re-encoded those bytes and
Python upb confirmed four present values and one absent field.

The [generated tests](../../../tests/fixtures/edition2024/typed_int32_consumer.rs)
cover duplicate booleans, a value with only bit 32 set, same-number records
with a different wire type, cache invalidation and both `parse` and
`parse_bytes`. The counter saw zero allocations while reading the four
new values from each parsed message. It excludes parsing, writes and
serialization. No timing or relative performance result follows from it.

## Local checks

Rust 1.100.0 on Linux x86-64, locked and offline for Cargo, with
`protoc` 35.1 unless indicated. Use [the pinned setup](../../RELEASE.md)
for the conformance runner and the compiler with Rust output. Use
`protoc` 36.1 only for the two source and preview descriptor tests.

```bash
export CARGO_NET_OFFLINE=true
cargo test --locked -p pbrs --test extensions --test plugin --test pbrs_build --test onboarding
cargo test --locked -p pbrs --test onboarding -- --ignored
# Set PROTOC_36 to the full path to protoc 36.1 for this command.
PATH="$(dirname "$PROTOC_36"):$PATH" PROTOC="$PROTOC_36" cargo test --locked -p pbrs --test plugin -- --ignored
cargo test --locked -p pbrs --lib --test codegen_compat --test differential_binary --test google_shared --test runtime
cargo +1.85.0 test --locked -p pbrs --lib --test extensions
cargo +1.85.0 test --locked -p pbrs --test plugin edition2024_selected
cargo test --locked -p pbrs --no-default-features --test extensions
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cargo deny --offline --locked check
bash scripts/regen-generated.sh --check
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
python3 -B -m unittest tests.test_release_context tests.test_plan_status tests.test_plan_lint -q
```

- All 5 extension, 66 plugin, 33 build and 17 onboarding tests passed,
  including all three compiler-specific cases above. The plugin suite
  builds a nine-test consumer and verifies that using an identifier with
  the wrong host fails compilation. The onboarding suite builds fresh
  consumers of the unpacked core and adapter crates without `protoc`.
- All 216 library, 12 codegen compatibility, 11 differential binary, 38
  Google shared and 63 runtime tests passed. The first library test build
  ran out of memory while archive tests were running. The successful
  rerun used one Cargo job after the archive tests finished.
- All 13 bundled bindings regenerated identically. Formatting and strict
  Clippy passed. Offline Cargo Deny passed with six unmatched policy
  warnings. There is no dependency, workflow or unsafe code change.
- Rust 1.85.0 passed 216 library, 5 extension and 17 focused plugin
  tests, including both generated consumers. The five extension tests
  also passed with default features off on stable. The `alloc-only` check
  passed for `thumbv7em-none-eabi`.
- The guide exposed a documentation checker bug. Path-only dependencies
  inherited a later table's version in the checker. The regression failed
  before `be493f9b0826e9f3b869b9882bf2c0bdb2ff917c` and now rejects only
  the stale requirement in its example. That commit changes the test
  harness alone.
- A separate Rust 1.85.0 plugin and `rustc --edition 2024` smoke test
  used a `limits.Item` with four extensions at tags 10–13. Defaults
  were `int64` minimum, `uint32` and `uint64` maximum, and `true`.
  Rust and Python upb agreed on absent values and presence after setting
  each field to its default. C++ decoded all four explicit values.
  [The plugin tests](../../../tests/plugin.rs) cover literal bounds
  and rejection of invalid descriptor text.
- The pinned `rust_out_shared` run passed 233 tests from 19 upstream
  suites, 15 local recursion cases and 6 unit tests. Its five documented
  exclusions remain. Google's shared extension fixture contains no
  runnable cases at this pin.
- All 28 documentation tests and 35 release-context and planner tests
  passed. The guide replay ran locally with both Rust examples and the
  linked schema. Independent user testing remains open.
- The [pinned native conformance result](conformance.json) records two
  required runs and one with recommended checks enforced. Each passed
  5,631 binary/JSON and 909 text cases with no skips or failures. The
  v35.1 runner stops at Edition 2023. The Edition 2024 evidence comes
  from the generated consumers and peer exchanges above.

## Where to continue

For CG-14b, try `f32_extension` and `f64_extension` on the same schema.
Check signed zero, NaN payloads and same-number varints before widening
typed access. Other scalar types, repeated values, enums, messages,
cross-file declarations and borrowed access remain open. UK-08 still owns
the official upb registry and ABI. No transport or speed claim changes.
