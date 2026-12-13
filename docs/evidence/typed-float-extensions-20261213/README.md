# Typed float and double extensions in generated Rust

GN-15b, 2026-12-13. [Try the tracing example](../../guides/codegen.md#read-and-write-typed-extensions)
to read a sample rate, tell an explicit default from an absent field and
check a NaN latency default.

Source `811104e6b9aecc6dad6d4f762f57ac20d9e0037b` adds opt-in `float`
and `double` access to native, owned Edition 2024 messages in the same file
as their extensions. It uses the existing fixed-width unknown records.
The getter scans backwards for the field number **and** wire type. An
unrelated varint with the same number cannot hide a float.

## What the plugin changed

On `63452e12657f99c7731699271fbdd830ed61c485`, the plugin rejected
`f32_extension` and `f64_extension` from
[Google's fixture](../../../vendor/google/rust/test/extensions.proto).
The positive generation test failed on that source. Both selections now
succeed. Two `protoc` 35.1 controls matched byte for byte on both revisions.

| Selection | SHA-256 of `rust/test/extensions.rs` |
| --- | --- |
| None | `9ce7fd50936cdfae71ba4903dd57066c0e230c6e8f2a6e849a32edd471155cf0` |
| Seven integer and boolean identifiers below | `f987253333f72a0fc9a13c4a6d808f6a8524d8304856f916cd96f864dc51c066` |

Run these commands from a checkout of either revision. The last two
selections are expected to fail on the baseline.

```bash
out=$(mktemp -d)
cargo build --locked --target-dir "$out/target" -p pbrs --bin protoc-gen-pbrs
generate_extensions() {
  local name opts=()
  for name in "$@"; do
    opts+=("--pbrs_opt=typed_extension=third_party_protobuf_rust_test.$name")
  done
  protoc -Ivendor/google rust/test/extensions.proto \
    "--plugin=protoc-gen-pbrs=$out/target/debug/protoc-gen-pbrs" \
    "--pbrs_out=$out" "${opts[@]}" && sha256sum "$out/rust/test/extensions.rs"
}
generate_extensions
generate_extensions i32_extension i32_extension_with_default i64_extension \
  u32_extension u64_extension bool_extension TestExtensions.nested_extension
generate_extensions f32_extension
generate_extensions f64_extension
```

## Reproduce the wire comparison

With a populated Cargo cache, `protoc` 35.1 on `PATH` and Python
`protobuf==7.35.1` using upb, run from the checkout containing this record.

```bash
export CARGO_NET_OFFLINE=true
python3 -B docs/evidence/typed-float-extensions-20261213/peers.py
RUSTUP_TOOLCHAIN=1.85.0 python3 -B docs/evidence/typed-float-extensions-20261213/peers.py
# Compile the linked guide and also replay the previous integer and boolean cases.
python3 -B docs/evidence/typed-varint-extensions-20261213/peers.py
```

[The replay](peers.py) builds the real plugin, generates Rust and Python
bindings and compiles a [standalone Rust consumer](peer.rs). The consumer
checks that an unedited message retains its original field order, then
copies the two values to a fresh message using only typed accessors.

C++ `protoc --encode` emitted tags 14 then 15. Deterministic Python upb
emitted 15 then 14. For each of four pairs, both inputs produced the same
fresh bytes in Rust. C++ decoded and re-encoded those bytes exactly.
Python upb confirmed presence and exact bits on both fields.

| `float` | `double` | Fresh Rust bytes, tag 14 first |
| --- | --- | --- |
| −0 | +0 | `7500000080790000000000000000` |
| +0 | −0 | `7500000000790000000000000080` |
| 1.25 | −2.5 | `750000a03f7900000000000004c0` |
| +∞ | −∞ | `750000807f79000000000000f0ff` |

A ninth case started with quiet NaN bits `0x7fc12345` and
`0xfff8000012345678`. Python upb, Rust typed get/set and Python upb again
preserved the payloads. C++ text displayed two `nan` values. This text
check covers classification only.

## Where the peers disagree

Ordinary `protoc` output normalizes defaults. To test raw descriptor input,
the replay replaces a `float` default in a descriptor set before loading it
in each peer. The [plugin tests](../../../tests/plugin.rs) pass raw
descriptors directly to the generator. It parses a decimal as `f64` and
then narrows to `f32` like pinned C++. It accepts explicit `inf`, `-inf`
and `nan`, rejecting numeric overflow. A NaN default emits a Rust `NAN`
constant so the generator host cannot choose the payload.

| Raw decimal | C++ descriptor output | Python upb, bits | Generated Rust, bits |
| --- | --- | --- | --- |
| `1.0000000596046448` | `1` | `3f800001` | `3f800000` |
| `3.4028235e+38` | `3.40282347e+38` | `7f7fffff` | `7f7fffff` for the normalized value |
| `1e39` | `inf` | Rejected | Rejected |
| `1.40129846e-45` | `1.40129846e-45` | Rejected | `00000001` |
| `-0` | `-0` | `80000000` | `80000000` |

The [generated consumer tests](../../../tests/fixtures/edition2024/typed_int32_consumer.rs)
exercise slice and bytes-backed parsing, duplicates, same-number varints
and wrong-width records, explicit zero, cache invalidation and clearing.
The allocation counter covers only the tested `get` and `has` calls after
parsing. There is no throughput, latency or competitor comparison here.

## Local verification

Use Rust 1.100.0, with 1.85.0 installed for the minimum-version checks.
Prepare the [pinned compiler](../../../scripts/build-pinned-protoc.sh)
with Rust output and the v35.1 conformance runner. Use `protoc` 36.1
only for the two preview and rejected-source tests.

```bash
export CARGO_NET_OFFLINE=true
cargo test --locked -p pbrs --test extensions --test plugin --test pbrs_build --test onboarding
cargo test --locked -p pbrs --test onboarding -- --ignored
# Set PROTOC_36 to the absolute path of protoc 36.1.
PATH="$(dirname "$PROTOC_36"):$PATH" PROTOC="$PROTOC_36" cargo test --locked -p pbrs --test plugin -- --ignored
cargo test --locked -p pbrs --lib --test codegen_compat --test differential_binary --test google_shared --test runtime
cargo +1.85.0 test --locked -p pbrs --lib --test extensions
cargo +1.85.0 test --locked -p pbrs --test plugin edition2024_selected
cargo test --locked -p pbrs --no-default-features --test extensions
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo fmt --all -- --check
rustfmt --edition 2024 --check tests/fixtures/edition2024/typed_int32_consumer.rs docs/evidence/typed-float-extensions-20261213/peer.rs
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo deny --offline --locked check
bash scripts/regen-generated.sh --check
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
python3 -B -m unittest tests.test_release_context tests.test_plan_status tests.test_plan_lint -q
```

- Rust 1.100 passed the 216 library, 12 codegen compatibility, 11 differential
  binary, 38 Google shared and 63 runtime tests. All 13 checked-in bindings
  regenerated identically. Formatting and strict Clippy passed. Offline
  Cargo Deny passed with six unmatched policy warnings.
- Rust 1.85 passed 216 library, 6 extension and 17 focused plugin tests.
  Both compilers passed the nine peer exchanges and the 11 generated
  consumer tests. Using an extension on the wrong host still failed
  compilation as expected.
- A separate 1.85 plugin smoke test used six defaults on a new message,
  `-0.0` and `nan` at both widths, `inf` for `float` and `-inf` for `double`.
  Rust and Python upb agreed on absent values and presence after setting
  each field to its default. C++ displayed all six explicit values.
- All 6 extension, 66 plugin, 33 build and 17 onboarding tests passed,
  including the three compiler-specific checks run separately. The cold
  build exercised the packaged core and both adapters without `protoc`.
  The six extension cases also passed with default features disabled.
  The `alloc-only` check passed for `thumbv7em-none-eabi`.
- The official Rust output path passed 233 tests from 19 upstream suites,
  plus 15 local recursion cases and 6 unit tests. Five documented upstream
  exclusions remain. The upstream extension stub has no runnable tests.
- All 28 documentation tests passed. The tracing guide compiled and ran
  locally. Independent user testing remains open.
- [Native conformance](conformance.json) passed twice with required checks
  and once with recommended checks enforced. Each run passed 5,631
  binary/JSON and 909 text cases with no skips or failures. The runner
  ends at Edition 2023. The Edition 2024 checks here come from the
  generated consumers and peer exchanges.

## Next step

For CG-14b, exercise `repeated_i32_extension` (tag 801) with a mixture
of packed and expanded records around an empty run. Test occurrence order,
clearing and unrelated fields against both peers. Other scalar encodings,
enums, messages, cross-file hosts and view access remain open. UK-08
tracks the separate upb registry and extension ABI.
