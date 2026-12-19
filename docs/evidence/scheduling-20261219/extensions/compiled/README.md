# Checking a runtime declaration against a compiled extension

[Failing test](https://github.com/mingley/pure-protobuf/commit/d1d0bc41cf82fab039bc59b215d34059906402ca) · [Fix](https://github.com/mingley/pure-protobuf/commit/8870837931a878284d1ab2841428380d1353ee5d) · [Previous check](../registry/)

The generated tables declare tag 103 as bytes on `Host` and a verified
string on `Host.Child`. With the formats profile, one pool omitted
the child's tag. The next declared it unchecked. Although the compiled
check still ran at parse time, registration reported success and could
add unrelated entries from that conflicting pool.

At d1d0bc41 the assertion expecting an error [failed](red.txt).
The builder now checks the linked table for each explicit non-verifying
declaration before inserting any tags. The test rejects both unchecked
strings and bytes on the child. The same tag remains valid on the parent.
After installation, invalid bytes in the unrelated tag 104 survive a
round trip. The failed registration did not partially take effect.

An unlisted tag in a compiled table could be unchecked or absent.
The generator stores only the verified numbers. A stale runtime pool
can still promote an unchecked compiled extension to verified if the
builder has received no conflicting declaration.

## Checks

[Strict-provenance Miri](miri.txt) passed the generated fixture at
88708379. The [safety argument](../../../../unsafe-invariants.md)
covers the linked, immutable MiniTable and the local reference.
The builder still stores only function pointers for the registered hosts.

Google v35.1 through Edition 2023 gave the same counts and individual
outcomes as [e4d70c62](../registry/). The runner performed two
required passes. Full coverage requires 5,631 binary/JSON and 909 text successes.

| Profile | Each required run | Recommended | Full gate |
| --- | --- | --- | --- |
| [Native](native.json) | 6,540 passed | 6,540 passed | Pass |
| [Generated with formats](rust-out-formats.json) | 6,540 passed | 6,540 passed | Pass |
| [Registered](rust-out-registered.json) | 2,835 passed, 3,705 skipped | Same | Fail |
| [Embedded](rust-out-embedded.json) | 2,835 passed, 3,705 skipped | Same | Fail |
| [Unregistered](rust-out.json) | 2,834 passed, 3,705 skipped | UTF-8 failure on 133 | Fail |

The formats fixture passed three tests. Registered, embedded and
unregistered each passed two. All 381 library, extension and kernel tests passed with `rust-out-extensions`,
as did the registry doc test, strict library Clippy and separate builds
with and without reflection.

## Replay

Start with the [pinned v35.1 runner](../../../../upb.md#protobuf-conformance-by-rust-backend).
Each invocation records its own summary. The first three profiles
report incomplete coverage. The unregistered one also fails the
recommended UTF-8 case for extension 133.

```bash
for profile in rust-out rust-out-registered rust-out-embedded rust-out-formats native; do
  bash scripts/conformance.sh --testee "$profile" || echo "$profile exited $?"
done
export PROTOC="$PWD/target/conformance-build/protoc"
manifest=tests/rust_out_conformance/Cargo.toml
cargo test --locked --manifest-path "$manifest" --features formats
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked --manifest-path "$manifest" --features formats extension_policy_is_scoped
```
