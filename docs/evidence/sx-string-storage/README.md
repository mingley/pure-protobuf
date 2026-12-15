# SX Small decode with inline strings

**December 15, 2026 · local dev-loop · [Replay](#reproduce) · [Storage costs](#storage-measurements)**

At [`a38798e`](https://github.com/mingley/pure-protobuf/commit/a38798e29ba8299f79b79bac9f26352dfad144e5),
pbrs decoded `Small` in **41.93–44.59 ns** against Prost 0.14.6 in
**79.64–79.74 ns**. The 25-byte string now fits inline and decoding
this input from a slice needs zero heap allocations. pbrs led all
ten codec cases in both orders and all 60 paired repeats on this host.
Only `Numbers` cleared 3× in both directions. The
[full SX comparison](../../gap-audit.md#sx-benchmark-coverage)
still needs the other codecs and separate client and server results.

## Standard SX runs

Each pair shows **pbrs / Prost** in ns per message. Ratios divide
Prost time by pbrs time. Each column covers three repeats, with
[pbrs first](pbrs-first.jsonl) or [Prost first](prost-first.jsonl).
Wins count individual repeats across both orders.

| Operation | pbrs first | Ratio | Prost first | Ratio | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small decode | 41.93 / 79.64 | 1.899× | 44.59 / 79.74 | 1.788× | 6/6 |
| Small encode | 15.06 / 24.30 | 1.614× | 14.57 / 24.66 | 1.693× | 6/6 |
| Nested decode | 636.81 / 738.93 | 1.160× | 690.76 / 751.59 | 1.088× | 6/6 |
| Nested encode | 150.57 / 354.56 | 2.355× | 153.81 / 354.65 | 2.306× | 6/6 |
| Numbers decode | 346.86 / 3,065.60 | 8.838× | 353.39 / 3,253.60 | 9.207× | 6/6 |
| Numbers encode | 58.14 / 4,026.77 | 69.260× | 57.11 / 4,037.41 | 70.695× | 6/6 |
| Strings decode | 4,405.70 / 4,769.60 | 1.083× | 4,492.77 / 4,803.49 | 1.069× | 6/6 |
| Strings encode | 533.12 / 730.62 | 1.370× | 530.57 / 724.35 | 1.365× | 6/6 |
| Large decode | 226,380.43 / 273,885.61 | 1.210× | 248,626.36 / 278,344.50 | 1.120× | 6/6 |
| Large encode | 26,951.57 / 80,410.45 | 2.984× | 27,674.62 / 79,724.68 | 2.881× | 6/6 |

`Strings` decode had the smallest lead at 1.069–1.083×. `Large`
encode reached 2.881–2.984×. The eight operations outside `Numbers`
remain below 3× in both orders. These results cover one build per
driver on one shared host.

The [preceding study](../sx-small-decode/README.md#standard-sx-runs)
reported 74.71–76.21 ns for `Small` decode with the previous runtime.
Those times came from earlier runs. The paired probes below compare
both revisions side by side.

The standard [driver](../../../bench/sx/src/main.rs) decodes a slice
and drops the result. Warm encoding reuses a parsed message and a
preallocated buffer. In particular, `Numbers` can reuse packed input.
[Reading the values](../sx-record-counts/README.md) and
[editing records](../sx-record-edit/README.md) are different workloads.
Each driver calibrates batches to about 100 ms, records the median
of 15 batch means, and runs on CPU 0. The table takes the median
of three such measurements per driver. No CPU quota throttling was
recorded during the standard runs.

## Storage policy

A 54-byte `Small` contains a 25-byte string and 25 bytes after it.
[The previous decoder](../sx-small-decode/README.md#storage-costs)
allocated 72 bytes to keep that field alive. The hypothesis was that
using padding already present in `ProtoString` could avoid copying the
frame during an owned decode (A3) and a decode with field reads (A5).

`ProtoString::from_bytes` now fits 26 bytes. The [checked parser](../../../src/lazy.rs)
still copies through 23 bytes inline. Above 23 it first tries an eligible
shared buffer, then applies the existing exact-copy rules for near-whole
or sparse fields. The parser keeps existing windows. When a private
parent would otherwise be created, it copies a 24–26 byte field inline
only if at most 26 bytes follow it. That leaves too little room for a
later string larger than the inline capacity. Otherwise it builds the
parent and the first view together from one allocation. The first view
uses a range already checked against the input. Both offsets and the
parent length still have to fit in `u32`.

[Before](base/layout.txt) and [after](trial/layout.txt), `ProtoString`,
`LazyStr` and `Repeated<LazyStr>` measured **32, 48 and 8 bytes** on
x86-64 Linux with `std` and **28, 32 and 4 bytes** on
`thumbv7em-none-eabi` with `alloc-only`. Alignment stayed at 8 and 4
respectively. These are compile-time measurements. No ARM code ran.

### Why limit the inline path?

- [Raising every threshold](variants/wide.patch) to 26 cost 96 extra
  instructions per warm write of 32 short strings from shared input
  (+5.99%). Four write controls exceeded the 1% limit.
- [Skipping the parent regardless of remaining input](variants/late.patch)
  passed all 128 flat controls. Six nested cases then used more allocations.
  With a 25-byte name and eight children holding 80-byte labels, requests
  rose from 12 to 19 and requested bytes from 2,728 to 2,792. Eager
  children had lost the parent they could otherwise share.
- [Adding the remaining-length check](variants/bounded.patch) cost 2.00%
  more instructions on dense slice decode. [Reusing existing parents
  first](variants/direct.patch) passed the instruction checks but lost all
  12 batch p50 pairs on 27-byte and 80-byte slice decode. Creating the
  first view alongside its parent fixed that loss in the measurements below.

[Replay the discarded versions](variants/replay.py) against the stored
profiles. The patches cover runtime code only. Apply one at a time to a
clean `c956a10` worktree with `git apply --unidiff-zero` to rebuild a probe.

## Storage measurements

[Before](base/s25-slice-drop.svg) and [after](trial/s25-slice-drop.svg)
profiles show `LazyStr::from_parse_span` falling from 363 to 92 inclusive
Callgrind instructions per `Small` decode. The frame copy and its final
reference release disappear. ASCII still requires a high-bit check.
Other bytes go through the UTF-8 validator.

Each arrow goes from `c956a10` to `a38798e`. Time is in ns per message.
Read includes a fresh parse. Clone and write exclude parsing.

| `Small` operation | Requests / bytes | Instructions | CPU | Batch p50 | Batch p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Slice parse and drop | 1 / 72 → 0 / 0 | 951 → 596 | 79.55 → 45.15 | 73.31 → 40.41 | 222.44 → 78.83 |
| Slice read | 1 / 72 → 0 / 0 | 1,059 → 697 | 83.21 → 54.12 | 76.12 → 49.10 | 268.41 → 80.66 |
| Slice clone | 0 / 0 → 0 / 0 | 128 → 124 | 22.68 → 15.19 | 19.83 → 13.22 | 26.72 → 17.68 |
| Slice write | 0 / 0 → 0 / 0 | 271 → 264 | 18.11 → 17.72 | 15.65 → 15.18 | 16.86 → 21.32 |
| Shared parse and drop | 0 / 0 → 0 / 0 | 866 → 867 | 87.29 → 88.66 | 81.29 → 80.94 | 231.56 → 285.00 |
| Shared read | 0 / 0 → 0 / 0 | 965 → 966 | 93.31 → 94.22 | 85.09 → 85.59 | 217.40 → 231.52 |

The new code won all 12 CPU, p50 and p99 pairs for `Small` slice
decode and read. Shared input already avoided the allocation and
showed no consistent gain. Slice write p99 increased, with six wins
in 12 pairs. Tail estimates varied on this shared host.

| Slice parse and drop | Instructions | CPU ns | Batch p50 ns | p50 wins |
| --- | ---: | ---: | ---: | ---: |
| 23 bytes | +0.17% | 44.45 → 44.20 | 40.38 → 41.00 | 0/12 |
| 24 bytes | −37.64% | 77.85 → 44.43 | 71.98 → 41.04 | 12/12 |
| 25 bytes ending in `東` | −25.06% | 78.19 → 48.35 | 73.83 → 44.44 | 12/12 |
| 26 bytes | −37.03% | 80.66 → 44.57 | 72.26 → 40.68 | 12/12 |
| 27 bytes | −2.70% | 80.44 → 75.07 | 73.23 → 68.85 | 12/12 |
| 30 bytes | −2.66% | 80.28 → 73.93 | 74.64 → 69.05 | 12/12 |
| 31 bytes | −2.65% | 80.34 → 76.23 | 74.14 → 69.95 | 12/12 |
| 80 bytes | −2.98% | 84.26 → 77.39 | 79.14 → 72.26 | 12/12 |
| Dense | −2.99% | 946.92 → 747.49 | 884.38 → 687.25 | 12/12 |
| Mixed | −3.05% | 590.10 → 454.03 | 525.50 → 430.69 | 12/12 |
| Sparse | +0.58% | 1,138.09 → 1,167.00 | 1,049.75 → 1,051.56 | 8/12 |
| SX `Strings` | +0.48% | 4,570.95 → 4,581.46 | 4,206.50 → 4,198.50 | 7/12 |

At 23 bytes batch p50 rose 0.62 ns in the median and lost every
pair. CPU split evenly. SX `Strings` still takes 89 requests and
9,969 bytes on both input paths. Its slice p99 rose from 11.43 to
12.24 µs, with five wins in 12.

The 4,523-byte `Strings` fixture contains 128 values. Of these, 87
are longer than 23 bytes and total 3,801 bytes. Each is too small to
keep the whole frame under the sparse-field rule. Their individual
copies account for 87 of 89 requests. The [generated parser](../../../src/codegen/parse.rs)
reserves space for the run in a [boxed vector](../../../src/repeated.rs).
The remaining 6,168 bytes match 128 × 48-byte slots plus a 24-byte
vector header. Reducing payload copies without pinning the frame
when a caller keeps one string is the next question.

### Controls and interpretation

[Profiles](base/costs.jsonl) and [candidate costs](trial/costs.jsonl)
cover 16 fixtures × two input types × four operations. The
[probe](strings.rs) changes only `Small.message` for the length controls.
`s25` reproduces the original bytes. `u25` and `u27` end with `東`.
Dense uses 32 strings of 25 bytes. Mixed and sparse alternate 25 and 80
bytes with 16 and 32 entries respectively, straddling the 1 KiB retention
threshold. `strings` uses the original SX input. Preflight checks compare
the generated pbrs and Prost fields and canonical bytes, release the
input owner and edit a clone independently.

- Slice uses `Parse::parse`. Shared clones an already shared `Bytes`
  handle for `Parse::parse_bytes` with an owner alive outside the sample.
- Drop parses and destroys the result. Read also touches every scalar
  and sums every string byte. Clone starts with a parsed value and drops
  the copy (A8). Write starts with a parsed value, reuses an output
  buffer and includes its clear (A2).
- [Timing](times.jsonl) uses 12 process pairs on CPU 0, six in each
  order. Each process runs 401 batches of 128 operations for `Small`,
  16 for mixed, 8 for dense and sparse and 2 for `Strings`. CPU divides
  process CPU time by operations. Wall p50 and p99 describe batch means.
  The table takes the median of each estimate across the 12 processes.
  These tails cannot establish single-message or RPC latency.
- Callgrind counts the same operation loop in eight batches, excluding
  setup and timers. A separate binary records allocation requests and
  requested bytes (A13) in four batches. These counts omit allocator
  overhead and do not measure peak memory.
- The [nested probe](nested.rs) uses `Nested` with 23, 25 or 27 byte
  names, 1, 2, 4 or 8 branches, 25, 30 or 80 byte labels and populated
  leaves. Four batches of 64 fresh parses cover both input types. Across
  [72 baseline cases](base/nested.txt) and [the same cases after](trial/nested.txt),
  four used fewer allocations and bytes. None used more.

### Regression checks

The 128 profiles passed the 1% instruction, allocation and requested
byte limit. The largest instruction increase was 0.58% for sparse
slice decode. Eight repository controls also passed
[before](base/guard.json) and [after](trial/guard.json) comparison.
Allocation counts, requested bytes and syscall counts stayed equal.
Instruction changes ranged from −0.03% to +0.44% by differential
Callgrind. Secondary wall times ranged from −11.5% to +8.5%. Use
the paired probes above for timing. Hardware counters were unavailable.

[Google protobuf v35.1](conformance.json) passed two required runs
and one recommended run through Edition 2023, each with 5,631 binary
and JSON cases plus 909 text cases and zero skips or failures.
[Boundary tests](../../../tests/string_arm.rs) cover valid and malformed
UTF-8 through 31 bytes, padded and near-whole strings on both inputs,
and byte-preserving proto2 reads. Keep the old policy if any of these
fail, container sizes grow, nested requests or bytes increase, or a
primary codec control exceeds the 1% regression threshold.

## Reproduce

Replay the recorded comparisons from this repository with Python 3.10+.

```sh
d=docs/evidence/sx-string-storage
for order in pbrs prost; do
    python3 -B bench/sx/report.py "$d/$order-first.jsonl"
done
python3 -B "$d/compare.py"
python3 -B "$d/nested.py" "$d/base/nested.txt" "$d/trial/nested.txt"
python3 -B "$d/variants/replay.py"
```

For a new run use Bash on Linux, CPU 0, `protoc`, Rust with the
`thumbv7em-none-eabi` target, Valgrind and strace. Follow the
[locked setup](../../../bench/sx/README.md#compare-the-rust-codecs)
to set `SX_GRPC_DIR` to the absolute path of `bench/grpc` in SX
[`a120d8b`](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md).
This host used the [reconstructed inputs and drivers](../sx-codec/README.md#reproduce-and-interpret).
Verify the [hashes](../../../bench/sx/fixtures.sha256) against a direct
checkout before using these results externally.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-string-storage"
work=$(mktemp -d)
bash "$d/prepare.sh" "$work"
base=c956a105d472360fed48760a426cc17413261959
trial=a38798e29ba8299f79b79bac9f26352dfad144e5
for role in base trial; do
    git worktree add --detach "$work/$role-src" "${!role}"
    (
        cd "$work/$role-src"
        export CARGO_TARGET_DIR="$work/target-$role"
        bash "$work/build.sh" "$work/$role"
        bash "$d/nested.sh" > "$work/$role/nested.txt"
        bash "$d/layout.sh" "$work/layout-$role" > "$work/$role/layout.txt"
        python3 -B "$d/compare.py" profile "$work/$role"
        python3 -B "$work/flame.py" "$work/$role/s25-slice-drop.cg"
    )
done
cmp "$work/base/layout.txt" "$work/trial/layout.txt"
python3 -B "$d/nested.py" "$work/base/nested.txt" "$work/trial/nested.txt"
taskset -c 0 python3 -B "$d/compare.py" pair "$work"
python3 -B "$d/compare.py" "$work"
(
    cd "$work/trial-src"
    export CARGO_TARGET_DIR="$work/target-trial"
    export GRPC_BENCH_ROOT="$work" REPEAT=3
    mkdir "$work/bin"
    cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p codec-prost
    cargo build --locked --release --manifest-path bench/sx/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/"codec-{pbrs,prost} "$work/bin/"
    "$work/bin/codec-pbrs" "$SX_GRPC_DIR/codec/data" --check
    for order in pbrs prost; do
        drivers='codec-pbrs codec-prost'
        if [[ $order == prost ]]; then drivers='codec-prost codec-pbrs'; fi
        file="$work/$order-first.jsonl"
        DRIVERS="$drivers" bash "$SX_GRPC_DIR/run-codec.sh" "$file"
        python3 -B bench/sx/report.py "$file"
    done
)
```

Run the repository controls in the same shell. The parser tests also
passed with `cargo +1.85.0`.

```sh
cells=codec.pbrs.owned_decode,codec.pbrs.parse_touch
cells+=,codec.pbrs.tags_32_owned_decode,codec.pbrs.tags_32_parse_touch
cells+=,codec.pbrs.small_name80_encode,codec.pbrs.small_name80_decode
cells+=,codec.pbrs.map_8_parse_touch,codec.pbrs.map_64_parse_touch
for role in base trial; do
    (
        cd "$work/$role-src"
        export CARGO_TARGET_DIR="$work/devloop"
        baseline=()
        if [[ $role == trial ]]; then baseline=(--baseline "$work/base/guard.json"); fi
        ./scripts/devloop.sh --iters 300 --repeats 3 --cells "$cells" \
            "${baseline[@]}" --out "$work/$role/guard.json"
    )
done
(
    cd "$work/trial-src"
    unset CARGO_TARGET_DIR
    cargo test --locked -p pbrs --lib --test string_arm --test runtime --test typed --test fuzz_parse --test depth
    cargo test --locked --release --manifest-path bench/sx/Cargo.toml
    ./scripts/conformance.sh
)
for role in base trial; do
    git worktree remove "$work/$role-src"
done
```

Measured on a shared AMD EPYC 9V74 running Linux 6.18.64 x86-64,
Rust 1.100.0, protoc 35.1 and Valgrind 3.24.0. Both drivers use
opt-level 3, fat LTO, one codegen unit, panic abort, Prost 0.14.6 and
bytes 1.12.2. [Binary hashes](hashes.txt) identify the local builds.
The timing and allocation probes rebuilt byte-for-byte from the runtime
commit. The standard Prost driver matched the preceding study's binary.
