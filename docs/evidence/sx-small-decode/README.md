# How close is SX Small decode to Prost?

**pbrs led by 3–6% in the four sets of medians, with one loss in 12
repeats.** The 25-byte string crosses a storage boundary. That cost
is repeatable. The reason an individual run changes rank remains open.

**PK-33d · local dev-loop · December 15, 2026 · [Source `f38a6d5`](https://github.com/mingley/pure-protobuf/commit/f38a6d5631328841e0a18e327c7a8a842ec7388c)**
[Standard runs](#standard-sx-runs) · [Storage costs](#storage-costs) · [Reproduce](#reproduce)

## Standard SX runs

All ten medians favored pbrs over Prost 0.14.6 in each run.
Only `Numbers` cleared the 3× goal consistently. Its warm encode
can reuse validated packed bytes. [Reading the elements](../sx-record-counts/README.md)
is a different workload. Other SX competitors remain unmeasured here.

Columns show Prost time divided by pbrs time for each build and driver
order. Wins count individual paired repeats.

| Operation | One, pbrs first | Two, Prost first | One, Prost first | Two, pbrs first | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small decode | 1.055× | 1.058× | 1.061× | 1.033× | 11/12 |
| Small encode | 1.650× | 1.707× | 1.681× | 1.630× | 12/12 |
| Nested decode | 1.165× | 1.154× | 1.164× | 1.163× | 12/12 |
| Nested encode | 2.277× | 2.216× | 2.500× | 2.413× | 12/12 |
| Numbers decode | 8.573× | 8.479× | 8.941× | 8.742× | 12/12 |
| Numbers encode | 66.575× | 66.076× | 74.022× | 67.178× | 12/12 |
| Strings decode | 1.053× | 1.069× | 1.102× | 1.039× | 11/12 |
| Strings encode | 1.355× | 1.383× | 1.422× | 1.409× | 12/12 |
| Large decode | 1.134× | 1.114× | 1.067× | 1.159× | 12/12 |
| Large encode | 2.915× | 3.104× | 2.955× | 3.073× | 12/12 |

`Small` decode in ns per message, median and range across three repeats.

| Build and first driver | pbrs | Prost | Small wins | All wins |
| --- | ---: | ---: | ---: | ---: |
| [one-pbrs](one-pbrs.jsonl) | 76.21 (75.32–76.50) | 80.37 (78.37–86.01) | 3/3 | 30/30 |
| [two-prost](two-prost.jsonl) | 75.90 (75.01–82.68) | 80.29 (78.04–82.02) | 2/3 | 28/30 |
| [one-prost](one-prost.jsonl) | 75.95 (75.31–77.08) | 80.57 (77.15–81.34) | 3/3 | 30/30 |
| [two-pbrs](two-pbrs.jsonl) | 74.71 (72.38–74.95) | 77.17 (76.59–78.43) | 3/3 | 30/30 |

Both losses occurred in the first repeat of build two with Prost first.
`Small` decode took 82.68 vs 82.02 ns and `Strings` decode took 5,399.97
vs 4,686.53 ns. The [earlier measurements](../sx-record-edit/README.md#standard-sx-codec-cases)
lost a `Small` median with pbrs first. This run used the same shipping
decoder. The order alone does not predict the winner.

## Storage costs

The `Small` message contains six scalars and the 25-byte string
`the request was not found`. The [slice parser](../../../src/lazy.rs)
allocates a private `Arc<[u8]>` for the entire 54-byte frame, then
keeps a window onto the string. On this host the allocation requests
72 bytes. Prost copies the 25-byte payload. Shared input removes
pbrs's allocation, yet pbrs **lost all 12 shared parse-and-drop
pairs** on CPU and wall p50. Allocation counts alone miss this cost.

These are separate diagnostics on the original fixture. The last
two columns give CPU / wall p50 / wall p99 in ns per operation, from
**batches of 256**. Instructions and allocation totals per operation
matched across builds. [Replay](#reproduce) for all ranges and wins.

| Input and work | Library | Requests / bytes | Instructions | Build one | Build two |
| --- | --- | ---: | ---: | ---: | ---: |
| slice-drop | pbrs | 1 / 72 | 942.1 | 74.95 / 69.13 / 227.16 | 77.76 / 69.44 / 257.85 |
| slice-drop | Prost | 1 / 25 | 989.0 | 77.72 / 70.73 / 196.39 | 75.83 / 71.57 / 205.76 |
| shared-drop | pbrs | 0 / 0 | 858.0 | 88.45 / 80.63 / 236.02 | 86.78 / 80.14 / 228.25 |
| shared-drop | Prost | 1 / 25 | 966.0 | 77.96 / 71.69 / 211.96 | 77.36 / 72.61 / 154.29 |
| slice-read | pbrs | 1 / 72 | 1050.1 | 96.87 / 74.27 / 200.30 | 84.24 / 73.88 / 227.06 |
| slice-read | Prost | 1 / 25 | 1080.0 | 90.47 / 76.72 / 187.19 | 82.57 / 75.70 / 197.52 |
| shared-read | pbrs | 0 / 0 | 957.0 | 89.96 / 83.15 / 191.05 | 92.02 / 83.90 / 247.77 |
| shared-read | Prost | 1 / 25 | 1057.0 | 93.04 / 85.28 / 210.72 | 93.81 / 87.55 / 269.59 |

Reading all fields after a slice parse added 108 instructions for
pbrs and 91 for Prost. The pbrs p50 stayed lower in 10/12 pairs,
but CPU won only 5/12. The p99 estimates vary widely. The additional
read work cannot explain the SX losses because SX drops without
reading.

### Where the instructions go

1. **Change just the string.** Truncating the fixture to [23 bytes of
   text](pbrs-len23-slice-drop.svg) uses inline storage and an ASCII
   check. At [24 bytes](pbrs-len24-slice-drop.svg), pbrs adds 343
   instructions on slice input. The string parser grows from 99 to
   358 instructions, including 109 in UTF-8 validation, 103 building
   a private wire buffer and 48 creating the window. Dropping the
   last `Arc` costs another 73. Even shared input adds 154 instructions
   at this boundary with zero requests on both sides. Prost adds five
   instructions in either mode.
2. **Hold the text at 25 bytes.** Retain just `code`, `message` and
   `id`. Widening the ID varint from three to four bytes moves the
   frame from 33 to 34 bytes. On a slice, pbrs crosses the
   [exact-copy boundary](../pk15-thresholds.md). Both sides allocate
   once, but the request grows from 25 to 56 bytes. Of the extra
   161 instructions, 137 occur in the string parser and ten in
   varint decoding. Validation stays at 114. On shared input the
   difference is only ten instructions. Prost adds seven either way.

| Slice parse and drop | Library | Requests / bytes | Instructions | Build one | Build two |
| --- | --- | ---: | ---: | ---: | ---: |
| len23 | pbrs | 0 / 0 | 594.0 | 48.09 / 42.64 / 160.16 | 46.06 / 42.43 / 133.09 |
| len23 | Prost | 1 / 23 | 979.1 | 78.47 / 68.03 / 270.62 | 74.83 / 69.50 / 206.83 |
| len24 | pbrs | 1 / 72 | 937.1 | 76.09 / 69.05 / 180.80 | 71.98 / 68.91 / 142.42 |
| len24 | Prost | 1 / 24 | 984.1 | 78.94 / 69.46 / 255.13 | 73.76 / 70.75 / 157.17 |
| frame33 | pbrs | 1 / 25 | 622.1 | 46.72 / 41.92 / 119.42 | 43.87 / 41.70 / 100.15 |
| frame33 | Prost | 1 / 25 | 708.1 | 56.87 / 54.32 / 112.24 | 62.46 / 53.58 / 124.07 |
| frame34 | pbrs | 1 / 56 | 783.1 | 70.61 / 64.57 / 211.12 | 71.38 / 65.25 / 197.62 |
| frame34 | Prost | 1 / 25 | 715.1 | 58.41 / 54.69 / 133.13 | 61.16 / 53.54 / 205.88 |

The [original string profile](pbrs-sx-slice-drop.svg) includes 363
instructions in `LazyStr::from_parse_span`. **PK-33e** will test whether
the existing representation can fit more text inline without increasing
object size. It must also cover mixed-length repeated fields, clones,
shared buffers, Unicode and 32-bit layouts. A blanket switch to copying
each payload risks losing the single shared allocation for dense fields.
This study changes no runtime behavior.

## What is measured

Both SX drivers decode from a slice into a fresh owned value and drop
it. Encoding reuses a parsed message and a preallocated buffer. Each
driver reports the median of 15 batches targeting 100 ms. Each table
cell uses three driver repeats, with both drivers pinned to CPU 0.
A win requires strictly less time in the same repeat. A ratio above one
favors pbrs. The four runs used build one with pbrs first, two with
Prost first, one with Prost first, then two with pbrs first.

The [diagnostic](small.rs) builds both generated implementations into
one consumer. It checks all six scalar fields, the exact string bytes,
and byte-for-byte serialization after dropping the shared input owner.
A valid multibyte string round-trips. Both ownership paths on both peers
must reject an invalid byte, an overlong sequence, a surrogate and a
truncated sequence in each of the five measured fixtures.

Each timed operation constructs, black-boxes and drops a fresh message.
The read variant also sums every string byte and consumes all scalars,
including the bit pattern of the double. Both shared variants clone a
pre-shared `Bytes` inside the measurement, with a live owner outside.
The one-time copy and promotion are excluded. A service receiving a
slice would have to pay to create that buffer.

[Timings](times.jsonl) use six pairs per cell per build, three per
peer order. Each process measures 401 batches of 256 operations. CPU
is total process CPU divided by 102,656. Wall p50 and p99 are percentiles
of batch averages within each process. The tables take the median of
the six estimates. These percentiles cannot describe a single call's
tail. [Costs](costs.jsonl) use separate binaries for allocation requests
and requested bytes (four batches) and Callgrind Ir (eight batches of the
timing binary). They include loop overhead. Requested bytes exclude
allocator overhead and give no peak or retained-memory estimate.

The standard and diagnostic numbers answer different questions. The
diagnostic includes a sampler and different generated code layout.
Neither measures RPC performance. See the [server frame-size controls](../sx-server/README.md)
for the separate HTTP/2 buffer effect.

## Reproduce

Replay from the repository root with Python 3.10 or newer. This checks
the four complete SX files, peer order, paired samples and profiles.
The per-cell output includes each build's p50 range and win counts
for CPU, p50 and p99.

```sh
d=docs/evidence/sx-small-decode
python3 -B "$d/measure.py"
python3 -B bench/sx/report.py "$d/one-pbrs.jsonl"
```

For fresh measurements use Linux, an available CPU 0 and the
[locked SX setup](../../../bench/sx/README.md#compare-the-rust-codecs).
Set `SX_GRPC_DIR` to the absolute `bench/grpc` path in SX commit
[`a120d8b`](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md).
This host could only use the [reconstructed checkout](../sx-codec/README.md#reproduce-and-interpret).
Compare the [fixture hashes](../../../bench/sx/fixtures.sha256) with a direct
checkout before any external claim.

```sh
set -euo pipefail
d=docs/evidence/sx-small-decode
work=$(mktemp -d)
out="$work/results"
mkdir "$out"
bash "$d/prepare.sh" "$work"
for build in one two; do
    export CARGO_TARGET_DIR="$work/target-$build"
    mkdir -p "$work/$build/bin"
    (cd "$SX_GRPC_DIR" && sha256sum -c "$OLDPWD/bench/sx/fixtures.sha256")
    cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p codec-prost
    cargo build --locked --release --manifest-path bench/sx/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/"codec-{pbrs,prost} "$work/$build/bin/"
    "$work/$build/bin/codec-pbrs" "$SX_GRPC_DIR/codec/data" --check
done
for pair in 'one pbrs' 'two prost' 'one prost' 'two pbrs'; do
    read -r build first <<< "$pair"
    drivers="codec-pbrs codec-prost"
    if [[ $first == prost ]]; then drivers="codec-prost codec-pbrs"; fi
    GRPC_BENCH_ROOT="$work/$build" DRIVERS="$drivers" REPEAT=3 \
        bash "$SX_GRPC_DIR/run-codec.sh" "$out/$build-$first.jsonl"
done
for build in one two; do
    CARGO_TARGET_DIR="$work/target-$build" bash "$work/build.sh" "$work/$build"
done
(cd "$work" && sha256sum {one,two}/{bin/codec-pbrs,bin/codec-prost,time,count}) > "$out/hashes.txt"
taskset -c 0 python3 -B "$d/measure.py" collect "$work" "$out"
for case in len23 len24 sx; do
    python3 -B "$work/flame.py" "$work/one/pbrs-$case-slice-drop.cg"
done
```

Recorded on a shared AMD EPYC 9V74, x86-64 Linux 6.18.64, Rust 1.100.0,
protoc 35.1 and Valgrind 3.24.0. Both release profiles use opt-level 3,
fat LTO, one codegen unit and abort on panic. The adapter and SX locks
both select Prost and prost-build 0.14.6 and bytes 1.12.2. The generated
Prost source was identical across drivers and both target directories.
Build one reused dependencies from a prior allocation probe. Build two
started with an empty target directory. The [executable hashes](hashes.txt)
differ for the pbrs drivers. Prost rebuilt byte-identically. The pbrs
`Small` decode batch, `Small::merge_inner` and `LazyStr::from_parse_span`
also had identical machine code across builds. This exercise measures
repeatability on one host with limited variation in compiled code.
