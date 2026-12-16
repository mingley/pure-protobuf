# Generated Rust serialization of small messages

**The first empty encode took 1.71 ns of CPU, down from 9.12 ns.** It
improved in all 48 paired comparisons. Prost took **0.69 ns**. A short ID
remains about twice as expensive as in Prost. The 80-byte name is faster
than Prost, but its cost rose in the caller that consumes a slice.

[Benchmark overview](../../../benchmarks/README.md#generated-rust) ·
[Before](https://github.com/mingley/pure-protobuf/commit/1929fd847c050c42f748677f891c5dd6c2a7dc73) ·
[After](https://github.com/mingley/pure-protobuf/commit/850f38e96e7ad1fb33afff167b1766a44135f23d) ·
[Replay](#replay)

## Returning an owned vector

Each peer constructs and drops a `Vec<u8>` inside the measurement. The
[driver](../cases.rs) passes ownership through `black_box`. Values are
median process CPU ns per operation. The change and speed ratio use
within-block ratios, then the median. Lower times and ratios above 1×
favor pbrs. The peer is Prost 0.14.4 linked into the updated executable.

| Operation | Before | After | Prost | Paired CPU change | Wins vs before | Prost / after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| first.empty | 9.12 | 1.71 | 0.69 | -81.3% | 48/48 | 0.405× |
| first.id0 | 9.21 | 9.30 | 1.72 | +0.3% | 22/48 | 0.187× |
| first.name0 | 9.51 | 9.52 | 9.52 | +0.7% | 20/48 | 1.007× |
| first.id7 | 19.24 | 18.66 | 9.52 | -3.0% | 35/48 | 0.506× |
| first.idwide | 20.00 | 20.30 | 16.54 | +1.0% | 18/48 | 0.813× |
| first.ada | 21.28 | 20.76 | 20.86 | -1.3% | 31/48 | 1.004× |
| first.name80 | 22.93 | 23.14 | 29.05 | +0.7% | 18/48 | 1.252× |
| cached.empty | 9.29 | 1.97 | 0.60 | -78.8% | 48/48 | 0.307× |
| cached.id7 | 17.88 | 17.85 | 9.60 | +0.3% | 22/48 | 0.535× |
| cached.ada | 19.52 | 19.59 | 20.67 | +0.0% | 24/48 | 1.069× |
| cached.name80 | 21.36 | 21.24 | 22.74 | -0.4% | 27/48 | 1.058× |
| build.empty | 0.30 | 0.56 | 0.29 | +88.8% | 0/48 | 0.502× |
| build.id7 | 0.84 | 0.84 | 0.29 | -0.0% | 24/48 | 0.348× |
| build.ada | 14.71 | 14.67 | 8.15 | -1.2% | 30/48 | 0.552× |

- **First** writes each freshly parsed message once. Parsing is outside
  the clock. **Cached** writes one warmed message repeatedly. **Build**
  constructs and drops the value without writing it.
- **Empty** has no declared fields. Prost uses a zero-sized type. pbrs
  preserves unknown fields and tracks serialized size. The driver checks
  unknown bytes on pbrs separately.
- **id0** and **name0** parse explicit proto3 defaults that emit no
  bytes. **id7** and **idwide** encode 7 and `i64::MIN`. **ada** and
  **name80** use three and 80 ASCII bytes.

We paired the builds on an AMD EPYC 9V74, Linux x86-64, CPU 2. Every four
blocks cross both build orders with both pbrs/Prost orders, using the same
peer order for both builds in each block. Case order is shuffled. The
[12 blocks](cpu.json) and [36-block repeat](longer.json) share binaries
and recorded no cgroup throttling. The [earlier study](../README.md)
used a different order. Compare within each table.

## Reading the bytes immediately

This [second consumer](controls.sh) passes the input reference and
returned byte slice through `black_box` and drops the vector in the loop.
Both callers use `serialize()` and `encode_to_vec()`. The slice check does
not compute a checksum or read every byte. This change in how the compiler
sees inputs and results moved some costs substantially. [12 blocks](slice.json)
and [36-block repeat](slice-repeat.json) use the same schedule as above.

| Operation | Before | After | Prost | Paired CPU change | Wins vs before | Prost / after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| first.empty | 3.14 | 0.88 | 0.59 | -72.1% | 48/48 | 0.669× |
| first.id0 | 3.44 | 3.43 | 0.87 | -0.3% | 26/48 | 0.253× |
| first.name0 | 3.76 | 3.75 | 4.04 | +0.4% | 22/48 | 1.070× |
| first.id7 | 10.80 | 10.72 | 9.54 | -1.4% | 28/48 | 0.901× |
| first.idwide | 12.76 | 12.78 | 16.82 | +0.5% | 23/48 | 1.300× |
| first.ada | 12.64 | 12.64 | 12.84 | -0.2% | 25/48 | 1.009× |
| first.name80 | 13.17 | 13.81 | 19.51 | +3.2% | 14/48 | 1.420× |
| cached.empty | 3.12 | 0.86 | 0.51 | -72.7% | 48/48 | 0.581× |
| cached.id7 | 10.68 | 10.59 | 9.67 | -0.2% | 25/48 | 0.903× |
| cached.ada | 11.60 | 11.30 | 12.72 | -0.7% | 29/48 | 1.121× |
| cached.name80 | 13.17 | 13.24 | 14.13 | +0.1% | 24/48 | 1.073× |
| build.empty | 0.29 | 0.57 | 0.29 | +92.0% | 0/48 | 0.493× |
| build.id7 | 0.85 | 0.85 | 0.28 | -0.4% | 25/48 | 0.330× |
| build.ada | 15.44 | 15.38 | 8.17 | +0.7% | 22/48 | 0.539× |

Adding `#[inline(never)]` to `serialize_nonempty` in the same generated
runtime slowed this caller by 39–57% on first writes of nonempty messages
against the original build in [12 blocks](held-slice.json). We dropped
that restriction. The first
80-byte name still used **3.2% more** paired CPU in this control. Repeat
with real consumers before drawing application-level conclusions.

## What changed

The [generated implementation](../../../../src/gen_support.rs) returns an
empty vector for a zero wire size. For nonempty output a helper checks the
full size before allocating, writes to a private vector and checks the final
length. The normal path has enough reserved space. A handwritten writer
that reports too few bytes can still grow the vector. [Runtime tests](../../../../tests/runtime.rs)
exercise both paths, including copy counters, unknowns and oversized input.

| Independent checks | Before | After |
| --- | ---: | ---: |
| First empty encode, instructions | [35](base.svg) | [19](candidate.svg) |
| Repeated empty encode, instructions | 35 | 21 |
| Edit a three-byte ID and serialize, instructions | 258 | 237 |
| Reuse a buffer for a one-byte ID, instructions | 51 | 51 |
| Timing driver text, bytes | 395,319 | 396,319 |

[Callgrind counts](ir.json) use the difference between 1,000 and 500
operations inside `output_window`. All 14 cases were flat or lower.
[Allocation requests and bytes](alloc.json) stayed flat in two counted
runs. The [41 extra controls](screen.json) compare 2,048 and 1,024
operations in separate drivers, including edits, reusable buffers, packed
batches, maps and unknown fields. The largest increase was 0.94% for the
short name. These are guest instructions. CPU and elapsed times can move
differently.

**Empty construction regressed in the default build.** Its loop has the
same seven instructions in both binaries. In the linked x86-64 drivers
the 21-byte loop starts at `0x2dd50` before and `0x2e2f0` after. Only the
second crosses a 64-byte boundary. In a separate [12-block alignment
control](aligned.json) we linked the same libraries with [64-byte function
alignment](align.sh). Both loops now fit within one 64-byte region.
Construction took 0.31 and 0.30 ns. First empty
encode still improved from 9.51 to 1.73 ns. The control suggests sensitivity
to code placement. The primary table retains the default build.

On `850f38e` the [native conformance checks](conformance.json) passed 5,631
binary/JSON and 909 text cases three times through Edition 2023.
[Debug gRPC interop](interop.json) recorded 164 passes, 34 unsupported
and no failures or retries with grpc-go, Tonic and native peers. The
[Google-generated kernel](../../../gap-audit.md#google-generated-protobuf-kernel)
has separate coverage. These are single-host development measurements.

## Would reserving at least two bytes help short integers?

No measured instruction saving. On `8f86430` we gave nonempty messages
a two-byte minimum reservation, enough for a tag and one value byte.
The [14-case check](minimum.json) kept the first ID 7 write at 184
instructions and ID 0 at 44. Four name cases and the wide ID each cost
one extra instruction. We stopped before timing and kept exact sizing.

## Replay

Run from the project root with Python 3.12. The public overview uses the
first table only.

```bash
d=docs/evidence/typed-serialize-20261216/empty
python3 -B "$d/paired.py"
python3 -B "$d/paired.py" --slice
python3 -B "$d/paired.py" --aligned
python3 -B "$d/paired.py" --held
python3 -B "$d/paired.py" --costs
python3 -B "$d/paired.py" --minimum
python3 -B "$d/screen.py" "$d/screen.json"
```

For new measurements use Rust 1.100.0, protoc 35.1, Valgrind 3.24, GNU
binutils, the pinned revisions and cached Cargo packages. Choose an
available idle CPU. Each first-encode window has 10,000 fresh values.
The commands use a fresh directory and verify [the source hashes](inputs.sha256)
and both generated modules. Our run reused the locked release dependency
directory and verified the generated source before linking. A fresh
offline Cargo build reproduced both timing executable hashes exactly.

```bash
set -euo pipefail
repo=$PWD
d=$repo/docs/evidence/typed-serialize-20261216/empty
out=$(mktemp -d)/trial
bash "$d/prepare.sh" "$repo" "$out"
cd "$out"
unset CACHE
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
taskset -cp 2 "$$"
manifest=source/tests/proof/codec_benchmark/Cargo.toml
sed -i '/^\[dependencies\]/,/^\[build-dependencies\]/{/^pbrs = /s/ }$/, default-features = false, features = ["json", "text"] }/;}; /^\[build-dependencies\]/,/^\[profile.release\]/{/^pbrs = /s/ }$/, default-features = false, features = ["codegen"] }/;}' "$manifest"
cargo build --locked --offline --release --manifest-path "$manifest"
mkdir sliced
for arm in base candidate; do
    bash build.sh "$arm" time
    bash build.sh "$arm" alloc
    bash "$d/controls.sh" "$repo" "$arm"
    ln -s "../$arm.slice" "sliced/$arm.time"
done
bash "$d/align.sh"
for mode in ir alloc; do
    python3 -B "$d/paired.py" --capture "$mode" --output "$mode.json"
done
python3 -B "$d/screen.py" screen.json --capture
for trial in cpu:12 longer:36; do
    python3 -B "$d/paired.py" --capture cpu --blocks "${trial#*:}" --output "${trial%:*}.json"
done
(cd sliced && python3 -B "$d/paired.py" --capture cpu --blocks 12 --output ../slice.json)
(cd sliced && python3 -B "$d/paired.py" --capture cpu --blocks 36 --output ../slice-repeat.json)
(cd aligned && python3 -B "$d/paired.py" --capture cpu --blocks 12 --output ../aligned.json)
for mode in '' --slice --aligned --costs; do
    python3 -B "$d/paired.py" --root "$out" $mode
done
```

To repeat the two-byte check, continue in the disposable directory above.
The original candidate executable is the baseline for this comparison.

```bash
cp candidate.time base.time
patch -d candidate -p1 < "$d/minimum.patch"
bash build.sh candidate time
python3 -B "$d/paired.py" --capture ir --output minimum.json
python3 -B "$d/paired.py" --root "$PWD" --minimum
```
