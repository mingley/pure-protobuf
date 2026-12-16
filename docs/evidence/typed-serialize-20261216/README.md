# How much does an owned encode cost?

[Latest measurements with both orders balanced](empty/README.md)

**On `f80b93b` an empty message took 9.58 ns of CPU to serialize, down from 12.65 ns.**
Prost 0.14.4 took 0.72 ns. First encode improved in 45 of 48 paired
runs. For a three-byte name the paired CPU change was +1.0%. The
80-byte name was faster than Prost on the median. None of these cases
reached 2× Prost on every repeat.

[Back to the benchmark overview](../../benchmarks/README.md#generated-rust) ·
[Previous pbrs](https://github.com/mingley/pure-protobuf/commit/10185649e497f2b109dba410a88e9f3a23125645) ·
[Updated serializer](https://github.com/mingley/pure-protobuf/commit/f80b93bb96fca43a2619dd0f8dc0478d48f8d715)

## Generated Rust vs Prost

Median process CPU in ns per operation on one Linux x86-64 host
(AMD EPYC 9V74, CPU 2). Changes and ratios use medians of **paired**
samples. A negative change means lower CPU than before. Ratios above
1× favor pbrs. Each result combines [12 blocks](cpu.json) and a
[36-block repeat](longer.json) on the same binaries. Neither run
recorded cgroup CPU throttling. This is a local comparison.

| Operation | Before | After | Prost | Paired CPU change | Wins vs before | Prost / after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| first.empty | 12.65 | 9.58 | 0.72 | -23.7% | 45/48 | 0.075× |
| first.id0 | 10.06 | 9.53 | 1.72 | -4.8% | 42/48 | 0.182× |
| first.name0 | 10.25 | 9.72 | 10.01 | -5.3% | 34/48 | 1.015× |
| first.id7 | 20.35 | 19.93 | 9.80 | -1.0% | 25/48 | 0.486× |
| first.idwide | 20.99 | 20.78 | 16.90 | -1.6% | 34/48 | 0.811× |
| first.ada | 21.84 | 22.56 | 21.36 | +1.0% | 21/48 | 0.972× |
| first.name80 | 24.29 | 23.40 | 29.30 | -2.1% | 28/48 | 1.263× |
| cached.empty | 12.39 | 9.64 | 0.62 | -20.7% | 47/48 | 0.064× |
| cached.id7 | 18.68 | 18.16 | 9.93 | -1.0% | 32/48 | 0.539× |
| cached.ada | 20.37 | 20.32 | 21.14 | -1.0% | 26/48 | 1.057× |
| cached.name80 | 22.27 | 21.72 | 23.34 | -1.7% | 30/48 | 1.059× |
| build.empty | 0.30 | 0.31 | 0.29 | +1.6% | 22/48 | 0.927× |
| build.id7 | 0.86 | 0.87 | 0.29 | +0.5% | 21/48 | 0.339× |
| build.ada | 15.55 | 15.14 | 8.39 | -1.4% | 34/48 | 0.547× |

- **first** serializes each freshly parsed message once. Parsing and
  dropping the message happen outside the clock. Both peers return
  and drop an owned `Vec<u8>` inside the timed window.
- **cached** repeatedly serializes one warmed value. **build** constructs
  and drops a value without encoding. The compiler can eliminate much
  of the work for trivial types. These are controls.
- **id0** and **name0** parse explicitly encoded proto3 defaults and
  emit zero bytes. **id7** encodes 7 and **idwide** encodes `i64::MIN`.
  **ada** and **name80** use strings of three and 80 ASCII bytes.

The [driver](cases.rs) checks output bytes, including a separate check
that unknown fields on `Empty` survive. It uses the [survey schema](../../../proto/codec_cases.proto)
and direct generated APIs. Each group of six blocks covers all orders of
three builds. The peer order was correlated with build order. pbrs ran
first in 40/48 earlier-build pairs and 8/48 updated-build pairs for each
case. Treat small changes in this series as inconclusive. Each timed
first-encode window holds 10,000 messages. The Prost column uses the
Prost linked into the updated binary. Keep the [broader survey](../readme-20261214/README.md#all-28-message-fixtures)
separate because its driver and build differ.

## What changed

The old `serialize()` reserved space before validating a generated
message’s wire size. [Checking the size first](preflight.patch)
prevents an oversized reservation but added seven guest instructions
for the one-byte ID. [The final version](candidate.patch) keeps the
error path cold and skips the writer for zero bytes. It checks the
full `u64` size before allocating and checks the actual written length
for nonempty messages.

[Callgrind](matrix.json) counted 50 → 35 instructions for the first
empty encode and 187 → 186 for the first ID of 7. All 11 encode cases
used fewer instructions. All three construction controls were unchanged.
Counts use the difference between 1,000 and 500 operations within
`output_window`. [Allocation requests and bytes](alloc.json) stayed
flat in two separate counted runs of 1,000 operations each. Empty output
already took zero requests. Instruction counts and allocation counts
each measure different work from CPU time.

[Runtime tests](../../../tests/runtime.rs) cover an oversized synthetic
size, the borrowed and mutable forms, unknown fields, and changing a
zero-byte message after sizing. On `f80b93b` the [native conformance suite](conformance.json)
passed all 5,631 binary/JSON and 909 text cases three times. The [live
gRPC matrix](interop.json) recorded 164 passes and 34 unsupported cases.
The [Google-generated kernel](../../gap-audit.md#google-generated-protobuf-kernel)
has separate coverage.

## Replay

From the repository root, read the recorded samples without rebuilding.

```sh
proof=docs/evidence/typed-serialize-20261216
python3 -B "$proof/summary.py"
for run in cpu longer matrix alloc; do
    python3 -B "$proof/compare.py" "$proof/$run.json"
done
```

To collect a new run, use a checkout containing the baseline commit,
Linux x86-64, Rust 1.100.0, protoc 35.1, Python 3.12, GNU ar, patch,
Valgrind 3.24 and cached locked dependencies. Choose one available idle
CPU. The build checks both generated modules before linking. Each arm
uses the same thin LTO profile and feature selection. The code below
only writes to a new directory.

```bash
set -euo pipefail
proof=$PWD/docs/evidence/typed-serialize-20261216
work=$(mktemp -d)/build
bash "$proof/prepare.sh" "$PWD" "$work"
cd "$work"
unset CACHE
sha256sum -c "$proof/inputs.sha256"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
taskset -cp 2 "$$"
manifest=source/tests/proof/codec_benchmark/Cargo.toml
sed -i '/^\[dependencies\]/,/^\[build-dependencies\]/{/^pbrs = /s/ }$/, default-features = false, features = ["json", "text"] }/;}; /^\[build-dependencies\]/,/^\[profile.release\]/{/^pbrs = /s/ }$/, default-features = false, features = ["codegen"] }/;}' "$manifest"
cargo build --locked --offline --release --manifest-path "$manifest"
for variant in base preflight candidate; do
    bash "$proof/build.sh" "$variant" time
    bash "$proof/build.sh" "$variant" alloc
done
for variant in preflight candidate; do
    bash "$proof/build.sh" "$variant" test
done
python3 -B "$proof/compare.py" matrix.json --capture ir
python3 -B "$proof/compare.py" alloc.json --capture alloc
python3 -B "$proof/compare.py" cpu.json --capture cpu --blocks 12
python3 -B "$proof/compare.py" longer.json --capture cpu --blocks 36
```
