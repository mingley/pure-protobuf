# Merging several packed runs without replacing the field

If you already have a `Wire`, pass one **complete payload** per
`Packed::append_wire` call. The first run in a new field can stay lazy.
Later runs reuse the field allocation and the decoded vector if it has
enough room. If you have a slice, call `append_bytes` directly. It already
reuses the field, and making a new `Wire` can introduce an extra copy.

On this host, merging eight two-value runs into a field reserved for 16
values went from **ten allocation requests to two**. Those two create the
field and its vector. The same eight runs starting from an empty field
went from eleven requests to four. This is a local **dev-loop** result
for a public Rust API. The [generated parser](../../../src/codegen/parse.rs)
usually borrows later varint payloads instead. Its
[Prost comparison](#generated-reads-against-prost) is separate.

## Try it

Run these in a checkout containing the
[change](https://github.com/mingley/pure-protobuf/commit/ff28e47de603eb13f76355d742d2ce30730f18a5).

```sh
cargo test --locked -p pbrs --doc append_wire
cargo test --locked -p pbrs --test repeated_storage wire_append_reuses
cargo test --locked -p pbrs --test codegen_compat frozen_parsers_merge
study=docs/evidence/packed-merge-20261213
python3 -B "$study/direct.py"
python3 -B "$study/generated.py"
```

The [storage test](../../../tests/repeated_storage.rs) starts with a
caller-owned vector containing 7 and caches the encoded bytes. A truncated
run fails validation without changing them. The next payload contains 128
and an overlong 3. The field releases its input owner, keeps the original
vector and encodes `07 80 01 03`. A further append also makes zero
allocation requests during the merge. On the
[baseline](https://github.com/mingley/pure-protobuf/commit/c3bcc6b8ac1ddc29d751bc4b2995d6d7915aeb25),
the first measured merge made one 104-byte request.

### Why publish after decoding?

A custom codec can write values and then fail or panic.
[`append_validated`](../../../src/packed.rs) invalidates the caches and takes
the values out of the field before decoding. If decoding succeeds,
the updated vector goes back in the existing field. Otherwise the
field is empty and can accept a new run. [Recovery tests](../../../src/packed/wire_tests.rs)
cover both the previous lazy run and the incoming run.

The [frozen v1 and v2 parsers](../../../tests/codegen_compat.rs)
still use `append_wire` for each occurrence. Both parse
`32 01 2a 32 02 80 01 32 01 07` into scores 42, 128 and 7, then emit
`32 04 2a 80 01 07`. Reducing the second run to `32 01 80` must fail,
even when a third run follows. Run `python3 -B "$study/check_peers.py"`
with protoc 35.1 and Python protobuf 7.35.1 (upb) to check the same
bytes with each Google implementation and both schema versions.

## Direct merge costs

**Hypothesis.** Replacing a box after every merge adds a request and
a free even when the vector already fits. Removing that work should
improve the seven `wire` cases that merge into existing storage.
The first lazy call and all `slice` cases are controls.

The [Rust consumer](merge.rs) appends `07 80 01` (7 and 128) one, two,
three or eight times, reads every value and drops the field. Both paths
start with the same owner outside timing. Each wire call clones the handle.
Each slice call borrows the payload. `reserved` includes `reserve(16)`
inside timing. `fresh` starts empty. Correctness checks compare the
values and canonical bytes before the 2,048 warmup iterations.

Baseline → change per operation, including growth requests at the full
new layout. CPU ratios are the median of paired **baseline / change**
times on CPU 4, then CPU 2. Higher is better. Callgrind estimates come
from subtracting counts at 500 and 1,000 iterations to remove fixed costs.

| Wire runs | Requests | Bytes | Instructions | CPU ratio on 4 / 2 |
|---|---:|---:|---:|---:|
| fresh 1 | 2 → 2 | 136 → 136 | 717 → 718 | 0.977 / 1.003 |
| fresh 2 | 3 → 2 | 240 → 136 | 1153 → 897 | 1.364 / 1.370 |
| fresh 3 | 5 → 3 | 408 → 200 | 2049 → 1539 | 1.462 / 1.440 |
| fresh 8 | 11 → 4 | 1056 → 328 | 4986 → 3206 | 1.895 / 1.895 |
| reserved 1 | 3 → 2 | 336 → 232 | 927 → 673 | 1.556 / 1.586 |
| reserved 2 | 4 → 2 | 440 → 232 | 1446 → 938 | 1.918 / 1.868 |
| reserved 3 | 5 → 2 | 544 → 232 | 1964 → 1202 | 2.032 / 1.973 |
| reserved 8 | 10 → 2 | 1064 → 232 | 4527 → 2495 | 2.317 / 2.305 |

All seven merges reduced instructions by 22–45% and allocations by
at least one request. The fresh one-run control took one additional
instruction and the same two requests. Its CPU time was 2.4% worse
in the first capture and within 1% in the longer capture. For eight
`append_bytes` calls with room reserved, requests stayed at two and
instructions fell from 2,271 to 2,183.

Warm p50 / p99 in nanoseconds. Each [first](direct/paired-tails.json.gz)
and [repeat](direct/long-tails.json.gz) distribution includes clock
overhead over 16 blocks of 1,024 separately timed operations.

| Wire runs | CPU 4 before | CPU 4 after | CPU 2 before | CPU 2 after |
|---|---:|---:|---:|---:|
| fresh 1 | 80 / 100 | 80 / 101 | 80 / 100 | 80 / 100 |
| fresh 2 | 130 / 141 | 100 / 101 | 130 / 151 | 100 / 110 |
| fresh 3 | 200 / 230 | 140 / 171 | 191 / 230 | 140 / 200 |
| fresh 8 | 471 / 561 | 261 / 361 | 471 / 561 | 260 / 301 |
| reserved 1 | 100 / 120 | 70 / 81 | 100 / 121 | 70 / 81 |
| reserved 2 | 160 / 190 | 90 / 110 | 160 / 181 | 90 / 101 |
| reserved 3 | 210 / 231 | 111 / 130 | 210 / 241 | 111 / 130 |
| reserved 8 | 471 / 521 | 220 / 260 | 461 / 521 | 220 / 231 |

### Where the instructions went

With 16 slots reserved, the [original profile](profiles/wirereserved8/base-1000.svg)
spent 4,024 of 4,527 instructions inside the eight wire calls, including
328 in `malloc`, 520 in `free` and 688 in `OnceLock::initialize`.
The [new profile](profiles/wirereserved8/trial-1000.svg) spent 1,992 of
2,495 there, including 1,024 in `PackedInner::append_validated`. Both
spent 600 instructions decoding and 264 validating the same values.
The remaining allocations are outside those calls. Inclusive costs
overlap. The first merge also works [without any reservation](profiles/wirefresh2/trial-1000.svg).

## Generated reads against Prost

Both [generated consumers](../packed-share-20261213/ownership.rs)
parse the same bytes, sum every mixed-width `int64` ID and drop the
message. Both borrow a slice or clone a `Bytes` handle inside timing.
Before measurement they check values, canonical bytes and a truncated
payload. Ratios use median paired process CPU times on the two CPUs.
For each block the comparator is the faster of the two linked
Prost 0.14.4 times. [Replay](generated.py) includes elapsed ratios,
both linked controls, requested bytes and separate 16-ID tails.

| IDs, input and runs | Instructions before → after | Requests after / Prost | Before / after | Prost / after |
|---|---:|---:|---:|---:|
| 16, slice, 1 | 2688 → 2686 | 5 / 3 | 0.989 / 1.002 | 0.809 / 0.807 |
| 16, slice, 2 | 3054 → 3035 | 5 / 3 | 1.020 / 1.033 | 0.677 / 0.672 |
| 16, slice, 8 | 4279 → 4176 | 5 / 3 | 1.120 / 1.118 | 0.639 / 0.639 |
| 16, shared, 1 | 2707 → 2708 | 4 / 3 | 1.017 / 0.984 | 0.653 / 0.649 |
| 16, shared, 2 | 2966 → 2950 | 4 / 3 | 1.023 / 1.026 | 0.656 / 0.659 |
| 16, shared, 8 | 4181 → 4081 | 4 / 3 | 1.111 / 1.121 | 0.702 / 0.703 |
| 256, slice, 1 | 15572 → 15570 | 4 / 7 | 0.989 / 1.015 | 1.413 / 1.401 |
| 256, slice, 2 | 16320 → 16301 | 5 / 7 | 1.016 / 1.012 | 1.393 / 1.399 |
| 256, slice, 8 | 20136 → 20033 | 9 / 7 | 1.031 / 1.031 | 1.174 / 1.170 |
| 256, shared, 1 | 15478 → 15479 | 3 / 7 | 0.997 / 0.997 | 1.397 / 1.431 |
| 256, shared, 2 | 16119 → 16103 | 4 / 7 | 0.986 / 1.014 | 1.344 / 1.415 |
| 256, shared, 8 | 19935 → 19835 | 8 / 7 | 1.009 / 1.022 | 1.149 / 1.154 |

Both builds lost all six 16-ID reads to Prost. The 256-ID reads
beat Prost on this input, and **none of the 12 reached 3×**.
The largest repeatable improvement in these comparisons came from
eight runs of 16 IDs. Today's bindings call `append_bytes` for later
runs. The new helper saves work there even though these bindings
already reused the allocation. The [shared read](profiles/shareeight16/trial-1000.svg)
still takes four requests for 328 bytes against Prost's three for 224 bytes.

On the two CPUs, p50 / p99 for this shared read moved from 270 / 431
to 241 / 401 ns and from 270 / 441 to 241 / 391 ns. Linked Prost
in the new build measured 170 / 280 and 170 / 181 ns. The clock
alone took 20 / 31 ns. Separate [owner probes](generated/owners.json)
show pbrs kept the 1,024-byte input and released the 1,025- and
65,536-byte inputs on parse in both builds. The
[168-case allocation sweep](generated/allocations.json) checks edits
and reads around growth boundaries.

### Why check cached reads too?

The [first version](first.patch) kept the two append implementations
separate and reborrowed the existing field after `take_vec`. It sped up
wire merges, but a cached sum of 16 IDs slowed down on both CPUs.
We extended that check to 4, 8, 16, 32 and 256 IDs over 24 paired
blocks. At 256 IDs the first version took about 42 ns compared with
22 ns before. The shared helper measured 27–28 ns. These are real
losses for these linked binaries, even though the timed sum never
calls either append function.

[Callgrind and objdump](cache_loop.py) found the same 30-byte inner
sum loop and 484,026 instructions over 1,000 reads on all three builds.
The loop started at offsets 0, 48 and 32 within a 64-byte region in the
baseline, first attempt and shared helper respectively.
The two [frame-size controls](../packed-share-20261213/ownership.rs)
also slowed 5–6% with the shared helper. Both repeatedly overwrite a
scalar before a single packed value. Both added one instruction out
of more than 17,500 and kept the same allocations.

A separate [diagnostic](aligned.sh) compiled the same generated
consumer with LLVM `-align-loops=64` on both sides. Both cached
loops then [started at offset 0](aligned/cache-loop.json).

| Control | Default CPU ratio on 4 / 2 | Aligned CPU ratio on 4 / 2 |
|---|---:|---:|
| Cached 256-ID sum | 0.795 / 0.815 | 1.003 / 0.982 |
| 1,024-byte frame | 0.941 / 0.949 | 0.999 / 1.005 |
| 1,025-byte frame | 0.952 / 0.952 | 1.009 / 1.000 |

This suggests placement sensitivity. The diagnostic changes the
alignment of other loops too, so it cannot prove a single cause.
The default losses above remain open. The shipped profile is unchanged.
Unmodified Prost shifted by more than 2% on six full reads in each
default capture. Treat small timing changes with caution.

### Does this also help fixed-width fields?

The [runtime-only fixed32 consumer](fixed.sh) uses `std` with the
other default features off. It appends two little-endian values per
run. A fresh slice decodes immediately, while the first wire payload
can stay lazy. Eight reserved wire runs improved by 2.27–2.28×
against the old runtime, with requests falling from ten to two.
A fresh single slice improved by 1.22–1.24× despite increasing from
519 to 524 instructions.

A single lazy fixed32 wire call followed by a read and drop **slowed
down**. Its paired CPU ratios were 0.987 and 0.986 initially.
At 400,000 iterations over 24 pairs they were
[0.980](fixed/single.csv.gz) and [0.977](fixed/single-repeat.csv.gz),
or about one additional nanosecond. It used six fewer instructions and
the same two allocations. The [int64 control](direct/single.csv.gz)
came within 0.2% on both CPUs with these longer windows. Keep this
fixed32 result open. The six built-in fixed-width codecs have a
[separate generated parser](../packed-wire-merge-20261212/README.md).

## Decision and limits

The seven direct merges meet the [dev-loop rule](../../plan/world-class/README.md).
Across the twelve primary generated reads, no case regressed by over
1% on both CPUs. No requests increased. The controls above must stay in
the comparison. Revisit this change if an isolated consumer repeats a
primary regression above 1%, the reserved storage test allocates,
or any decoder accepts a truncated occurrence.

The runtime at `ff28e47de603eb13f76355d742d2ce30730f18a5` passed these checks. The
[Google report](conformance.json) covers Edition 2023 and earlier.
Each of the two required runs and one recommended run passed 5,631
binary/JSON and 909 text cases. The upstream suite entry point passed
248 tests across 19 Google suites and one local suite with its documented
exclusions. Stable passed 379 library and integration tests, and Rust 1.85
passed 317 in the smaller set. Bare-metal `alloc-only` was compile-checked.
Linux requires `std` for that feature. The offline dependency check used
the local advisory snapshot. No new unsafe code, dependencies or CI jobs.
No Miri, sustained load, full release run or cross-host claim in this pass.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test differential_binary --test google_shared --test codegen_compat
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --doc
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p pbrs --no-deps
cargo deny --offline --locked --workspace check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
```

## Next experiment

Look at vector growth on short split fields. In the [eight-run trace](profiles/shareeight16/trial-1000.svg),
`grow_one` accounts for 728 of 4,081 instructions per read,
including 482 in `realloc`. Measure where the vector grows on
two, three and eight runs. Check whether the first merge can
avoid one growth without guessing a large capacity from the
byte length. Retain one-run lazy behavior and existing bounds
on wide values. Include the [first-call controls](direct/single.csv.gz),
cached sums, frame ownership and long mixed inputs in the next run.
Repeat on independent release binaries before attributing small
timing changes to a particular operation. Kernel, reflection and gRPC
comparisons remain separate [open goals](../../gap-audit.md).

## Replay the measurements

The commands in [Try it](#try-it) check the saved API and generated
captures using only Python. The [direct](direct/paired.json) and
[generated](generated/paired.json) records pin the executable hashes.
For the other comparisons from the repository root, use

```sh
study=docs/evidence/packed-merge-20261213
python3 -B "$study/direct.py" --results "$study/fixed"
python3 -B "$study/cached.py" --single --results "$study/direct"
python3 -B "$study/cached.py" --single --results "$study/fixed"
python3 -B "$study/cached.py" --results "$study/first"
python3 -B "$study/cache_loop.py" "$study/first"
python3 -B "$study/cached.py"
python3 -B "$study/cache_loop.py"
python3 -B "$study/cached.py" --aligned --results "$study/aligned"
python3 -B "$study/cache_loop.py" "$study/aligned"
```

To collect new samples, use a full checkout on Linux with Rust 1.100.0,
protoc 35.1, Python 3.12, Valgrind 3.24, GNU patch and objdump. The
capture used release builds with ThinLTO and one codegen unit on one
shared AMD EPYC 9V74. Samples alternate build and peer order within
16 paired blocks. The [longer repeat](direct/long.json) quadruples
the iterations on another CPU. The cached follow-up uses 24 blocks.
Replace 2 below with a permitted CPU other than the highest one.
Do not run the measurements in parallel.

```sh
set -eu
study="$PWD/docs/evidence/packed-merge-20261213"
work=$(mktemp -d)
cd "$work"
for build in base trial; do
  bash "$study/build.sh" "$build"
  bash "$study/build-merge.sh" "$build"
done
(cd merge && python3.12 -B "$study/direct.py" --capture 2 && bash "$study/profile.sh")
(
  cd trial
  python3.12 -B "$study/../packed-getter-20261213/sweep.py" --capture
  python3.12 -B "$study/generated.py" --capture 2
  python3.12 -B "$study/cached.py" --capture 2
  python3.12 -B "$study/cache_loop.py" --capture
)
bash "$study/fixed.sh"
(cd fixed && python3.12 -B "$study/direct.py" --capture 2)
for folder in merge fixed; do
  (cd "$folder" && python3.12 -B "$study/cached.py" --single --capture 2)
done
bash "$study/aligned.sh"
(
  cd aligned
  python3.12 -B "$study/cached.py" --aligned --capture 2
  python3.12 -B "$study/cache_loop.py" --capture
)
```

To investigate the discarded implementation, use a fresh work directory,
run `build.sh base` followed by `build.sh first` and repeat only the
`cd trial` group above. The [first cached samples](first/cached.csv.gz)
and [repeat](first/repeat.csv.gz) use that version.
