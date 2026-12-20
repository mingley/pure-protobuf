# Explicitly unchecked extensions

At [aa24bbd98](https://github.com/mingley/pure-protobuf/commit/aa24bbd9855b9e8bd710e00176b088571986fb91)
a manual registration could require UTF-8 for a compiled bytes extension.
A stale pool could do the same. Both assertions [failed](red.txt).
At [932a4fe7](https://github.com/mingley/pure-protobuf/commit/932a4fe7a5da3cbc75593e90bd9305fb2c220dbb)
both paths check every conflict before inserting any tags for that host.
The tests cover nested hosts, undeclared tags, failed multi-tag registration,
legacy tables, repeat preparation, maximum numbers and unknown-field round trips.

One sorted static slice keeps verified numbers unchanged. The generator
marks in-range unchecked declarations with bit 31, outside the 29-bit field
number. It checks the descriptor map keys and tag numbers first. Missing
unchecked-only hosts are optional. Regenerate from a coherent descriptor set
and use the matching runtime to get the new check. Older bindings still
work but omitted this information. No check recovers declarations absent
from both the bindings and the pool.

## Results on December 20, 2026

Google v35.1 through Edition 2023 reproduced [all five previous outcomes](../compiled/).
Each required column applies to both passes.

| Profile | Required | Recommended | Full gate |
| --- | --- | --- | --- |
| [Native](native.json) | 6,540 passed | 6,540 passed | Pass |
| [Generated with formats](rust-out-formats.json) | 6,540 passed | 6,540 passed | Pass |
| [Registered](rust-out-registered.json) | 2,835 passed, 3,705 skipped | Same | Fail |
| [Embedded](rust-out-embedded.json) | 2,835 passed, 3,705 skipped | Same | Fail |
| [Unregistered](rust-out.json) | 2,834 passed, 3,705 skipped | UTF-8 failure on 133 | Fail |

Rust 1.100 passed 384 library, extension and kernel tests, the registry
doc test and strict library Clippy with `rust-out-extensions`. The formats,
registered, embedded, default and combined fixture builds passed 4, 3, 2,
2 and 4 tests. The three extension tests [passed Miri](miri.txt) with
strict provenance (nightly f80689d74).

## Replay

Use protoc 35.1 on PATH. At the test-only revision run the first loop
with `extensions::` appended to the test command to reproduce the failures.

```sh
manifest=tests/rust_out_conformance/Cargo.toml
for f in formats registered-extensions embedded-extensions; do
  cargo test --locked --manifest-path "$manifest" --features "$f"
done
cargo test --locked --manifest-path "$manifest"
cargo test --locked --manifest-path "$manifest" --all-features
cargo test --locked -p pbrs --features rust-out-extensions --lib --test extensions --test upb_kernel
cargo test --locked -p pbrs --features rust-out-extensions --doc RustOutUtf8Extensions
cargo clippy --locked -p pbrs --features rust-out-extensions --lib -- -D warnings
for f in rust-out-extensions reflect,rust-out-extensions codegen reflect; do
  cargo check --locked -p pbrs --lib --no-default-features --features "$f"
done
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked --manifest-path "$manifest" --features formats extensions:: -- --test-threads=1
for f in rust-out rust-out-registered rust-out-embedded rust-out-formats native; do
  status=0
  CONFORMANCE_OUTPUT_DIR="$PWD/target/check-$f" bash scripts/conformance.sh --testee "$f" || status=$?
  echo "$f $status"
done
```

Expect exits 1, 1, 1, 0, 0. Inspect each `summary.json` before interpreting
a nonzero exit. A build failure would invalidate the comparison.
