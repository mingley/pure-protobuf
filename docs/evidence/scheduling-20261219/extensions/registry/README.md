# Conflicting UTF-8 decisions across extension pools

[Regression test](https://github.com/mingley/pure-protobuf/commit/52f1ce6ca27bf3df65214302cef91504df064b8f) · [Fix](https://github.com/mingley/pure-protobuf/commit/e4d70c62d83b8775c5ecd99273ffddaaf29a7888) · [Fixture](../../../../../tests/rust_out_conformance/src/extensions.rs)

A descriptor pool explicitly declared field 103 as bytes. The first
registration returned zero verified strings, and the builder forgot
the bytes declaration. A second pool then registered the same tag
on an alias of the same generated host as a verified string. That
would reject a valid bytes payload containing `ff`. The new test failed
at this registration on 52f1ce6c.

The builder remembers explicit decisions until installation. It checks
for a disagreement across the entire host before adding any entries.
The installed registry keeps only verified strings. Missing declarations
are allowed. The test covers both orders, a manual registration, an
alias, valid and invalid UTF-8, nested messages and an unregistered tag.
It also checks that the earlier tag 101 stayed unchanged on failure.

Two independent builders cannot compare policies. A single stale pool
and a mismatch against a policy compiled into the MiniTable can still
go undetected. The decoder needs schema information to distinguish
a verified string extension from an unknown length-delimited field.

## Checks at e4d70c62

All 306 library, seven extension and 68 kernel tests passed. Each of
the three generated test configurations passed its two fixtures.
The registry doctest, strict library Clippy and both runtime checks
with default features disabled passed.

The pinned v35.1 runner repeated each required pass twice and the
recommended pass once. The counts below are per pass. The unregistered
failure appears as a warning in both required runs and an unexpected
failure in the recommended run.

| Testee | Binary and JSON passed | Text passed | Full gate |
| --- | ---: | ---: | --- |
| [Unregistered](rust-out.json) | 2,834 | 0 | Failed on field 133 and incomplete |
| [Registered](rust-out-registered.json) | 2,835 | 0 | 3,705 unsupported |
| [Embedded](rust-out-embedded.json) | 2,835 | 0 | 3,705 unsupported |
| [Generated with formats](rust-out-formats.json) | 5,631 | 909 | Passed |
| [Native](native.json) | 5,631 | 909 | Passed |

The failing case is `Recommended.Editions.ProtobufInput.RejectInvalidUtf8.String.Extension`.
The input `aa 08 04 a0 b0 c0 d0` has tag 133, length four and invalid
UTF-8. The schema-free testee returned those bytes unchanged.

## Reproduce

Use the [pinned toolchain](../../../../upb.md#protobuf-conformance-by-rust-backend).
The conformance script prepares the upstream checkout and protoc.
Run each profile separately and retain the summary even for a failing
or partial profile.

```bash
for profile in native rust-out rust-out-registered rust-out-embedded rust-out-formats; do
  bash scripts/conformance.sh --testee "$profile" || echo "$profile exited $?"
done
export PROTOC="$PWD/target/conformance-build/protoc"
cargo test --locked -p pbrs --features rust-out-extensions --lib --test extensions --test upb_kernel
cargo test --locked --manifest-path tests/rust_out_conformance/Cargo.toml --features embedded-extensions
cargo test --locked --manifest-path tests/rust_out_conformance/Cargo.toml --features registered-extensions
cargo test --locked --manifest-path tests/rust_out_conformance/Cargo.toml
cargo test --locked -p pbrs --features rust-out-extensions --doc RustOutUtf8Extensions
cargo clippy --locked -p pbrs --features rust-out-extensions --lib -- -D warnings
cargo check --locked -p pbrs --no-default-features --features rust-out-extensions --lib
cargo check --locked -p pbrs --no-default-features --features reflect,rust-out-extensions --lib
```
