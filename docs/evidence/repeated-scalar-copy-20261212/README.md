# Replacing repeated scalars in generated messages

[Copy a repeated field](../../guides/codegen.md#copy-a-repeated-field) ·
[Earlier copy benchmark](../repeated-copy-20261212/README.md) ·
[Reproduce](#reproduce)

[`cbad872`](https://github.com/mingley/pure-protobuf/commit/cbad8724ab673db662cd3ec8c468ef2823bcd409)
reduced CPU time on every populated ID copy length in the eight-pair
repeat. Reusing a destination for 256 IDs took 22.08 ns, down from
40.22 ns. **Prost still leads on the median for this case.** In the
separate six-block comparison the new code took 23.23 ns and Prost
took 22.35 ns. The overall [3× goal](../../scoreboard.md#generated-bindings-and-reflection)
remains open.

**Trade-off.** A fresh empty copy cost 0.56–0.83 ns more per operation
by CPU median across three cores, losing 21 of 24 pairs. This operation
still creates the 104-byte packed state. Reusing an existing empty vector
improved from 7.50 to 5.00 ns in the longer repeat. If you repeatedly
replace the same field, [keep the destination](../../guides/codegen.md#copy-a-repeated-field).

## What still cost time after PK-32b

PK-32c · A13 and A15 · local dev-loop, December 12, 2026. At
[`d523155`](https://github.com/mingley/pure-protobuf/tree/d5231556496b7e8b76e2d4b25c3f9edb3e1a1c96),
a warm 64-ID replacement took 231 Callgrind instructions (Ir) for pbrs
and 99 for Prost 0.14.4. Neither requested heap memory. Of those 231,
165 were in `RepeatedMut::copy_from`, 38 in `Packed::force_vec` and
28 in the driver including inlined work. That made it possible to test
the cost of copying separately from changing the packed storage layout.

The hypothesis was that a slice copy would reduce instructions for
primitive types whose views are identical to the values. Target the
fresh and warm copies of 64 and 256 signed 64-bit integers. Keep tiny,
odd-length and kilobyte-scale inputs, parse, full read, append, short
string and parse-replace-serialize controls.

## What changed

The compiler can now select an ordinary slice copy for batches of `i32`,
`u32`, `i64`, `u64`, `f32`, `f64` and `bool` in vector-backed fields.
The default still converts each view to an owned value. Indexed arena
copies remain separate because an invalid enum value can occur between
valid entries. Only existing packed fields invalidate cached data. Fresh
fields begin with an empty decoded vector.

In [the old profile](base.svg), `RepeatedMut::copy_from` accounted for
835,850 of 1,204,810 Ir under main. In [the new profile](candidate.svg)
the copy is inlined. Main dropped to 870,327 Ir for the same 5,000 copies
including setup and warmups. The differential measurements on warm
vectors attribute 76 Ir per operation to the same library routine in
both pbrs and Prost. The remaining 89 Ir in pbrs include 38 for preparing
the packed field. Prost has 23 remaining. The `size` text column for this
consumer changed from 401,909 to 400,849 bytes.

### Results and limits

[All 37 cases](samples.json) used the same [generated API, inputs and
checks](../repeated-copy-20261212/README.md#what-the-comparison-measures).
All six peer orders ran with a fresh process per peer, 64 warmups and
100,000 operations (50,000 for strings and round trips). Sources were
already readable. Copy replaces a field on a new message, reuse keeps
the vector warm, and round trip parses an existing three-ID message,
replaces the numbers and serializes. Each column below reports a cost
per operation. CPU is the median process CPU time. The Prost column is
the range of paired ratios. Above 1 favors pbrs. The last column uses
the median of eight [longer alternating pairs](repeat.json) with
500,000 operations (125,000 for strings, full reads and round trips).
We retained outliers, including the 256-ID reuse block.

| Operation | Count | Median CPU ns, base / new / Prost | Ir, base → new / Prost | Requests, new / Prost | Bytes, new / Prost | Paired Prost / new | Longer base / new |
|---|---:|---:|---:|---:|---:|---:|---:|
| Copy | 0 | 28.27 / 28.59 / 11.71 | 297 → 245 / 46 | 1 / 0 | 104 / 0 | 0.406–0.422× | 0.989× |
| Copy | 1 | 36.13 / 31.77 / 25.86 | 492 → 441 / 256 | 2 / 1 | 136 / 32 | 0.770–0.874× | 1.108× |
| Copy | 2 | 36.17 / 34.23 / 25.30 | 523 → 469 / 254 | 2 / 1 | 136 / 32 | 0.693–0.760× | 1.046× |
| Copy | 64 | 44.27 / 37.95 / 25.67 | 630 → 535 / 320 | 2 / 1 | 616 / 512 | 0.650–0.702× | 1.171× |
| Copy | 256 | 77.09 / 62.30 / 51.63 | 1211 → 924 / 707 | 2 / 1 | 2152 / 2048 | 0.791–0.870× | 1.233× |
| Copy | 1024 | 187.37 / 116.35 / 108.04 | 2552 → 1495 / 1280 | 2 / 1 | 8296 / 8192 | 0.903–0.939× | 1.575× |
| Reuse | 0 | 7.61 / 5.71 / 1.12 | 90 → 71 / 18 | 0 / 0 | 0 / 0 | 0.132–0.228× | 1.498× |
| Reuse | 32 | 9.71 / 8.30 / 4.58 | 175 → 118 / 52 | 0 / 0 | 0 / 0 | 0.472–0.659× | 1.227× |
| Reuse | 64 | 13.82 / 11.19 / 6.30 | 231 → 165 / 99 | 0 / 0 | 0 / 0 | 0.552–0.583× | 1.249× |
| Reuse | 256 | 40.64 / 23.23 / 22.35 | 567 → 309 / 243 | 0 / 0 | 0 / 0 | 0.552–1.203× | 1.824× |
| Reuse | 1024 | 153.69 / 78.54 / 75.61 | 1911 → 883 / 817 | 0 / 0 | 0 / 0 | 0.814–0.972× | 1.922× |
| Round trip | 64 | 444.71 / 448.96 / 345.96 | 7364 → 7285 / 6123 | 11 / 3 | 1440 / 800 | 0.596–0.818× | 0.999× |
| Tags | 64 | 629.39 / 636.14 / 1512.56 | 5940 → 5940 / 23924 | 2 / 65 | 3096 / 1910 | 2.365–2.807× | 1.001× |
| Append | 64 | 41.35 / 41.72 / 26.94 | 583 → 571 / 365 | 2 / 1 | 616 / 512 | 0.591–0.655× | 0.978× |
| Parse + sum | 64 | 331.54 / 337.93 / 275.03 | 5341 → 5341 / 4994 | 4 / 5 | 1144 / 992 | 0.783–0.844× | 0.994× |

The [counter check](measure.py) compares the change in Callgrind Ir
between 1,024 and 2,048 operations and verifies two independent allocation
counts. Allocation requests include reallocations at their full requested
size. Counts and bytes stayed identical to the pbrs baseline on all cases.
All four targets improved by at least 2% in Ir. No case exceeded the 1%
regression limit in Ir, calls or requested bytes.

In the longer repeat the four targets improved in 8/8 pairs each. The
64-ID round trip was flat. The 64-ID append control lost six of eight
CPU pairs (0.978×) despite using 12 fewer instructions. Recheck that
control and fresh empty copies before changing first-use storage again.
Roll back the optimization if the instruction or allocation regression
limit is exceeded on repeat, or if the ownership or wire tests fail.

Next isolate the 38 Ir for packed mutation with an already decoded
destination, with and without cached output. Compare empty field setup
on sparse and populated messages before considering the PK-32 storage
change, which still depends on SB-26. These local measurements establish
no tail latency, retained memory, kernel or RPC result.

## Rejected trials

### A misleading instruction win

The [first internal trial](bulk.json) chose `Vec::extend_from_slice` for
the seven primitive types. The vector path and indexed arena loop still
shared a single function. All four targets passed the 2% instruction rule
and no case lost over 1% in instructions, allocation calls or bytes.
Yet a [longer CPU repeat](bulk-repeat.json) found that reusing space for
32 or 64 IDs was slower in seven of eight pairs for each length.
The median paired old/new CPU ratios were 0.862× and 0.937×. Fresh
two- and three-ID copies also lost seven pairs. We rejected that version.

### Check first use separately

Separating indexed arena copies and inlining the storage choice addressed
those warm-vector losses. A fresh empty copy still took more CPU time in
23 of 24 additional pairs. We tried skipping redundant cache resets on
first use and moving cache preparation into a method for existing fields.
We checked these stages with [the empty-field repeat](empty.py), using
eight alternating pairs of 1.5 million operations each per CPU. Each
number below is the median of the paired base / trial process CPU ratios.

| Empty-copy trial | CPU 4 | CPU 3 | CPU 2 | Faster pairs |
|---|---:|---:|---:|---:|
| [Inline copy dispatch](inline-empty.json) | 0.964× | 0.963× | 0.963× | 1/24 |
| [Skip resets on first use, kept](empty.json) | 0.971× | 0.971× | 0.972× | 3/24 |
| [Separate cache preparation](prepared-empty.json) | 0.930× | 0.936× | 0.930× | 1/24 |

Separating the allocation into a dedicated function also lost [23 of 24 pairs](outlined-empty.json).
Forcing the packed accessors inline brought empty fresh copies close to the
baseline but made the generated mutator itself larger. In the [warm
controls](forced.json), an empty replacement rose from 90 to 96 Ir and
a singleton from 105 to 109. We rejected that version as well.

## Correctness and scope

[Generated-message coverage](../../../tests/runtime.rs) copies all seven
primitive types from a parsed message. The destination previously held
different values and had already been serialized. Wire equality checks
that the output contains no stale bytes and preserves NaN payloads,
signed zeros and integer extremes. The existing [ownership tests](../../../tests/runtime.rs)
and [arena test](../../../tests/upb_kernel/map.rs) cover the non-scalar
and rejected-enum paths. The internal choice defaults to ordinary view
conversion for generated types. No new trait requirement, unsafe code,
dependency, storage layout or wire policy.

```sh
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test upb_kernel --test google_shared
cargo test --locked -p pbrs --doc copy_from
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime --test upb_kernel -- -D warnings
cargo test --locked -p pbrs --test documentation
bash scripts/test-rust-out-shared.sh --offline
```

A standalone Rust 2024 consumer generated `Ids` and `Packet` via
`pbrs::codegen::compile_protos` and ran the [guide examples](../../guides/codegen.md#copy-a-repeated-field).
Replacing the same vector with 64, 32, 0, 1, 256 and 17 IDs preserved all
values and serialized bytes. The [shared suite](../../../scripts/test-rust-out-shared.sh)
covered 19 upstream suites and one local regression suite. Its five
file exclusions and two scoped exclusions still apply.

### Conformance with a partial SDK

QG-21 arose while checking this change. The local SDK contained
`src/google/protobuf` and `rust/test`, with neither `editions` nor
`conformance/test_protos`. On `cbad872` Google's v35.1 runner reported
4,473 successes and 1,049 unexpected failures on the first required
pass, starting with `Required.Editions_Proto3.ProtobufInput.ValidDataScalar.DOUBLE[0].JsonOutput`.
The test program returned `missing desc`. The unchanged build script
from `d523155` reproduced the same incomplete 31,431-byte descriptor set.
This was a build-input problem independent of the scalar copy operation.

[`1afaef2`](https://github.com/mingley/pure-protobuf/commit/1afaef27e34cc9cf8cdb81c2dd39241d295a413c)
requires all fixture paths before invoking `protoc`. Otherwise the build
copies the bundled descriptors. The [regression test](../../../tests/build_script_fallback.rs)
failed on the old script with a single valid schema and passed with
the fix. Running the new script with the sparse checkout and with all
Google sources at `35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03` produced
the same 74,748 bytes as `vendor/google/conformance_fds.bin` (SHA-256
`03b4f586925bb91792337b844fa50f5a623232603b83eecf2e31fb6f0700c40a`).

[Two required passes and one recommended pass](conformance.json)
each passed 5,631 binary/JSON and 909 text tests without skips on
`1afaef2`. This tests the native pbrs conformance binary through Edition
2023. The [original Google Rust test program](../kernel-google-conformance-20261207/README.md)
uses a different entry point and has separate limits.

We reused the [pinned runner](../kernel-google-conformance-20261207/builds.json)
with SHA-256 `a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`
and its matching libraries. To repeat with an existing runner, set
`RUNNER` to its absolute path from a clean checkout with the SDK inputs
under test. Otherwise [conformance.sh](../../../scripts/conformance.sh)
builds the upstream runner and checks a full checkout.

```bash
cargo test --locked -p pbrs --test build_script_fallback
cargo build --locked --release -p pbrs --bin conformance
out=$(mktemp -d)
testee="${CARGO_TARGET_DIR:-target}/release/conformance"
for pass in required_1 required_2 recommended; do
  mkdir "$out/$pass"
  flags=()
  if [[ $pass == recommended ]]; then flags+=(--enforce_recommended); fi
  "$RUNNER" "${flags[@]}" --maximum_edition 2023 --output_dir "$out/$pass" \
    "$testee" > "$out/$pass/runner.log" 2>&1 || exit 1
done
python3 -B scripts/conformance-report.py "$out" "$(cat vendor/google/PIN)" \
  "$(cat vendor/google/SHA)" "$(git rev-parse HEAD)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  2023 "$(git diff --quiet HEAD -- && echo 0 || echo 1)"
```

## Reproduce

Run the reports from the repository root with Python 3.10 or later.
`--bulk` replays the rejected version for comparison.

```sh
proof=$PWD/docs/evidence/repeated-scalar-copy-20261212
python3 -B "$proof/measure.py" before
python3 -B "$proof/measure.py" samples --bulk
python3 -B "$proof/measure.py" repeat --bulk
python3 -B "$proof/measure.py" samples
python3 -B "$proof/measure.py" repeat
for trial in inline prepared outlined; do
  python3 -B "$proof/empty.py" --trial "$trial"
done
python3 -B "$proof/empty.py"
```

For a fresh capture on Linux, use a checkout with both commits and a
scratch directory. The empty-field repeat needs three allowed CPUs. The [build script](build.sh) reuses the locked
[consumer](../../../tests/proof/codec_benchmark/Cargo.toml) and identical
[driver](../repeated-copy-20261212/copy.rs). This run used an AMD EPYC
9V74 VM, CPU 4, rustc 1.100.0, protoc 35.1, Python 3.12.14 and Valgrind
3.24.0. The baseline executables were the previous PK-32b candidate,
whose build inputs still match `d523155`. Compare the hashes in
[before.json](before.json) with [PK-32b](../repeated-copy-20261212/samples.json).
Paths and debug information can change rebuilt binary hashes.

```sh
repo=$PWD
proof=$repo/docs/evidence/repeated-scalar-copy-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/measure.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/measure.py" samples --run
  python3 -B "$proof/measure.py" repeat --run
  python3 -B "$proof/empty.py" --run
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs reuse 64 5000
    callgrind_annotate --inclusive=yes "$name.flame" > "$name.txt"
  done
)
```
