# Copying and mutating absent Google-generated message views

All eight public controls passed on fixed pbrs and Google’s Rust/upb 4.35.1-release runtime. The preceding pbrs kernel passed three. Five operations lost typed state after a generated absent view was copied into a writable message. The destination now keeps its schema when the source has no field slots. [Fix](https://github.com/mingley/pure-protobuf/commit/02da9367adc2efc0c9cfac8659a48e9a83a9931a) · [Per-case results, library and fixture hashes](observations.json)

| Generated operation | Stock pbrs | Fixed pbrs | Google Rust/upb |
| --- | --- | --- | --- |
| Replace a populated Address with an absent view, mutate it and serialize it | Failed | Passed | Passed |
| Copy a default Person over collections, then insert and mutate children | Failed | Passed | Passed |
| Own a view from chained absent getters, mutate and serialize it | Failed | Passed | Passed |
| Add copied empty children to map and repeated fields, then mutate them | Failed | Passed | Passed |
| Replace a oneof scalar with an absent message and mutate the selected child | Failed | Passed | Passed |
| Existing Person round trip, ordinary deep copy and allocated-empty child, zero-field unknown copy | 3 passed | 3 passed | 3 passed |

The Person checks cover known and unknown field replacement, parent presence, singular setters and nested mutator `copy_from`. The controls read serialized results back through their generated types. A separate pbrs raw-pointer self-copy preserved a known string and an unknown field. The Google comparison uses Rust’s safe generated API, where an exclusive destination borrow precludes passing its own borrowed view. [Person tests](../../../rust_out_person/tests/roundtrip.rs) · [Additional controls](controls.rs)

## Packaged candidate

The optimized core built from the unpacked `pbrs-0.2.4.crate` at `6cccf5a` passed all eight generated cases and the pbrs raw self-copy control. The replay compared all 81 regular archive files with the source tree recorded by Cargo, then linked directly to its rlib. Its three generated-source hashes and eight public results matched the Google Rust/upb run. The crate SHA-256 is `27a727f67cee104890287eabe9380302ed0f1334138a7916073713c69097dc62`. [Archive identity, rlib hash and full results](candidate-6cccf5a.json)

## Replay

Use Python 3.11 or newer, official protoc 35.1 and the Rust compiler that built the supplied library. The script reads dependency and native-library paths from Cargo’s JSON build output, regenerates the two fixture schemas in a temporary directory and links the checked-in Person bindings to the selected runtime. The captured runs used Rust 1.100.0. The archived stock build came from `ded7b60`; its `copy_msg` exactly matches `7373870`, the parent of the repair.

From the checkout containing the fixed Person tests, build or reuse one runtime at a time. This ordinary local Cargo command exercises the checked-in consumer:

```sh
cargo +1.100.0 test --locked --offline --manifest-path rust_out_person/Cargo.toml --test roundtrip
```

For the larger comparison, prepare the pbrs core or a Rust consumer with the exact `protobuf = "=4.35.1-release"` dependency. Keep the listed artifacts in place. The peer lockfile is the same one used for the official conformance run. [Google dependency lock](../kernel-google-conformance-20261207/google.lock)

```sh
proof=docs/evidence/kernel-default-view-copy-20261207
scratch=$(mktemp -d)
export RUSTC=$(rustup which --toolchain 1.100.0 rustc)

cargo +1.100.0 build -p pbrs --lib --locked --offline --no-default-features \
  --message-format=json > "$scratch/core.jsonl"
python3 "$proof/replay.py" --repo "$PWD" --runtime pbrs --artifacts "$scratch/core.jsonl"

mkdir -p "$scratch/peer/src"
cp docs/evidence/kernel-google-conformance-20261207/google.lock "$scratch/peer/Cargo.lock"
cat > "$scratch/peer/Cargo.toml" <<'TOML'
[package]
name = "google-rust-upb-35"
version = "0.0.0"
edition = "2021"
[workspace]
[dependencies]
protobuf = "=4.35.1-release"
TOML
printf '%s\n' 'fn main() {}' > "$scratch/peer/src/main.rs"
cargo +1.100.0 build --manifest-path "$scratch/peer/Cargo.toml" --locked --offline \
  --message-format=json > "$scratch/google.jsonl"
python3 "$proof/replay.py" --repo "$PWD" --runtime google --artifacts "$scratch/google.jsonl"
```

With a stock pbrs build, add `--expect regressed` to check the five specific failures. For a packaged-core check, build the unpacked `.crate`, pass that build’s artifact log to `--artifacts`, and pass the original file to `--archive`. The replay verifies every archive file against the library build’s manifest directory and records the package digest and Git revision. It compiles the test driver without compiling a second copy of the runtime. [Replay](replay.py)
