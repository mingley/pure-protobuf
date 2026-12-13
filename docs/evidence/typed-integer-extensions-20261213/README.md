# Integer extensions in generated Rust

GN-15c, 2026-12-13. [Try the clock offset and bit flags example](../../guides/codegen.md#read-and-write-typed-extensions).
Use the same checkout for the plugin and runtime. These six new selections
are unreleased.

Source `e85ae06d06556b212ebe04be971724de2c98c84f` adds the remaining
integer encodings to opt-in singular Edition 2024 extensions on owned
messages declared in the same file. For example, the generated identifier
for `sint32` selects ZigZag encoding when a caller passes an `i32`. That
choice lives on the identifier. Generated messages keep their existing
storage and parser. Reading still scans the existing unknown records.

## Check the wire behavior

Run from the repository root with `protoc` 35.1 on `PATH`, Python 3.10+
with `protobuf==7.35.1`, and a populated Cargo cache.

```bash
export CARGO_NET_OFFLINE=true
for backend in upb python; do
  PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION="$backend" \
    python3 -B docs/evidence/typed-integer-extensions-20261213/peers.py
done
RUSTUP_TOOLCHAIN=1.85.0 PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=upb \
  python3 -B docs/evidence/typed-integer-extensions-20261213/peers.py
# Compile and run the linked guide from its actual code blocks.
PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=upb \
  python3 -B docs/evidence/typed-varint-extensions-20261213/peers.py
```

[The replay](peers.py) builds the plugin, generates Rust and Python from
[one schema](../../../tests/fixtures/edition2024/integer_extensions.proto)
and compares the descriptor set with the checked-in fixture. C++ via
`protoc --encode` and each Python backend produce their own input.
[The Rust consumer](peer.rs) checks an unchanged round trip, then builds
a fresh message using only the typed getters, presence checks and setters.
That second step catches implementations that merely forward unknown fields.

All six cases passed on both backends with Rust 1.100.0 and on upb with
Rust 1.85.0. They cover absence, explicit defaults, explicit zero, mixed
values, minima and maxima. Each fresh Rust output matched the C++ encoding
in tag order. C++ decoded and re-encoded it identically. Python checked every
value and presence bit. For the mixed case, the resulting fields were

| Tag | Type | Value | Bytes including tag |
| --- | --- | --- | --- |
| 1 | `sint32` | −1 | `08 01` |
| 2 | `sint64` | −2 | `10 03` |
| 3 | `fixed32` | `0x01234567` | `1d 67 45 23 01` |
| 4 | `fixed64` | `0xfedcba9876543210` | `21 10 32 54 76 98 ba dc fe` |
| 5 | `sfixed32` | −2 | `2d fe ff ff ff` |
| 6 | `sfixed64` | −1 | `31 ff ff ff ff ff ff ff ff` |

A separate edit uses duplicate tags, a 33-bit varint, two records with the
wrong wire type for their tag, and an unrelated field. The last matching
`delta` is −1 after truncating the varint to 32 bits and decoding ZigZag.
The last `mask` is 2. Setting `delta` to −3 and clearing `mask` leaves the
three unrelated records intact. The field order differs.

| Writer | Edited bytes |
| --- | --- |
| Rust | `0d 0b000000 18 03 78 07 08 05` |
| Python upb and pure Python | `08 05 0d 0b000000 18 03 78 07` |

The replay checks the two outputs with C++ and Python. The
[generated consumer tests](../../../tests/fixtures/edition2024/typed_int32_consumer.rs)
also verify Rust record order and cache invalidation. The mixed-record test
counted zero allocations for two getters and one presence check. This is a
functional regression check. It does not measure throughput or establish a
Prost ratio.

## Compare the plugin with the baseline

On `16b8185aad40c8b8d020ea889604df57aff4f961`, the plugin rejected each of
the six selections individually and the generated consumer failed at
`integers.delta`. All six now work. To repeat on either checkout, set
`fixtures` to the absolute path of the **new** fixture directory when
testing the old source. Run the commands below from the chosen checkout.

```bash
fixtures=${fixtures:-"$PWD/tests/fixtures/edition2024"}
out=$(mktemp -d)
cargo build --locked --target-dir "$out/target" -p pbrs --bin protoc-gen-pbrs
plugin="$out/target/debug/protoc-gen-pbrs"
for name in delta offset mask bits error shift; do
  protoc -I"$fixtures" integer_extensions.proto "--plugin=protoc-gen-pbrs=$plugin" \
    "--pbrs_out=$out" "--pbrs_opt=typed_extension=integers.$name"
done
generate_extensions() {
  local name opts=()
  for name in "$@"; do
    opts+=("--pbrs_opt=typed_extension=third_party_protobuf_rust_test.$name")
  done
  protoc -Ivendor/google rust/test/extensions.proto "--plugin=protoc-gen-pbrs=$plugin" \
    "--pbrs_out=$out" "${opts[@]}" && sha256sum "$out/rust/test/extensions.rs"
}
generate_extensions
generate_extensions i32_extension i32_extension_with_default i64_extension \
  u32_extension u64_extension bool_extension TestExtensions.nested_extension \
  f32_extension f64_extension
```

The [Google schema](../../../vendor/google/rust/test/extensions.proto)
gave byte-identical Rust on both revisions.

| Selection | SHA-256 of `rust/test/extensions.rs` |
| --- | --- |
| None | `9ce7fd50936cdfae71ba4903dd57066c0e230c6e8f2a6e849a32edd471155cf0` |
| Nine prior identifiers above | `22355c0ad97b7321c274a9fead9ff7a7dc0bd68c387caeb2ea8a27f13a308893` |

## Local checks

Use the [pinned protobuf source](../../../vendor/google/PIN) and `protoc`
35.1. Set `PROTOC_36` to the absolute path of `protoc` 36.1 for the two
preview and rejected-source tests. The commands assume a populated Cargo
cache, the pinned conformance runner and the indicated Rust targets.

```bash
export CARGO_NET_OFFLINE=true
cargo test --locked -p pbrs --lib --test codegen_compat --test differential_binary --test google_shared --test runtime
cargo test --locked -p pbrs --test plugin --test extensions --test pbrs_build --test onboarding --no-fail-fast
cargo test --locked -p pbrs --test onboarding -- --ignored
PATH="$(dirname "$PROTOC_36"):$PATH" PROTOC="$PROTOC_36" cargo test --locked -p pbrs --test plugin -- --ignored
cargo +1.85.0 test --locked -p pbrs --lib --test extensions
cargo +1.85.0 test --locked -p pbrs --test plugin edition2024_selected
cargo test --locked -p pbrs --no-default-features --test extensions
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo fmt --all -- --check
rustfmt --edition 2024 --check tests/fixtures/edition2024/typed_int32_consumer.rs docs/evidence/typed-integer-extensions-20261213/peer.rs
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo deny --offline --locked check
bash scripts/regen-generated.sh --check
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
python3 -B -m unittest tests.test_release_context tests.test_plan_status tests.test_plan_lint -q
```

- Rust 1.100.0 passed 218 library, 12 codegen compatibility, 11 differential
  binary, 38 Google shared and 69 runtime tests. All 13 bundled bindings
  regenerated identically. Strict Clippy and formatting passed. Offline
  Cargo Deny passed with six unmatched policy warnings.
- Rust 1.85.0 passed 218 library, 7 extension and 17 selected plugin tests.
  Both compilers passed all 13 tests inside the generated consumer and
  rejected the wrong-host example. The seven extension tests also passed
  without default features on stable. The `alloc-only` check passed for
  `thumbv7em-none-eabi`.
- All 7 extension, 17 onboarding, 33 build and 66 plugin tests passed on
  stable, including three compiler-specific checks run separately. This
  includes a cold consumer of the packaged core and both adapters without
  `protoc`, plus the pinned descriptor comparisons.
- The official Rust output path passed 248 tests across 19 upstream suites
  and one local regression suite, plus six unit tests. The runner documents
  five excluded files and two scoped exclusions. The upstream Rust extension
  stub contains no runnable tests.
- [Native conformance](conformance.json) passed two required runs and
  one recommended run. Each passed 5,631 binary/JSON and 909 text cases
  with no failures or skips. This runner ends at Edition 2023. The
  generated consumer and peer tests above cover the new Edition 2024
  selections.
- The linked guide compiled and ran locally. Independent user testing
  remains open.

## Where to continue

CG-14b still covers repeated fields, strings, bytes, enums, messages,
groups, cross-file hosts and views. Start with `repeated_i32_extension`
(tag 801) and [the existing reflection exchange](../reflection-packed-20261213/README.md#check-the-repeated-extension).
Check edits around empty packed runs and interleaved expanded values
before enabling generated selection. The separate upb registry and
extension ABI remain under UK-08.
