# Reading 1,000 short arrays in SX Large

**PK-33 · local dev-loop · December 15, 2026 · [Before](https://github.com/mingley/pure-protobuf/commit/127c5306098a456463b964bc29d78b74b2420360) · [After](https://github.com/mingley/pure-protobuf/commit/1d10c088ddbe08e3b99d23b1950273bd1b711f1b)**

Reading all 6,000 unsigned counts in a parsed message for the first
time now takes **1,025 allocation requests, down from 1,742**. Parsing
and then reading costs **5,030 requests, down from 5,747**. Prost
0.14.6 pays for its arrays during parsing and takes 3,812 requests
for both operations together. The first read alone compares different
amounts of work.

The [SX fixture](../sx-codec/README.md) contains 1,000 records, with
200 records for each array length from four to eight. Each count takes
one or two bytes. Originally, 742 arrays grew from four slots to eight.
Another 58 arrays contained eight consecutive
two-byte values. The existing bulk decoder already handled those
with one allocation. After this change only 25 arrays still grew twice.
Those five-element arrays encode in seven or eight bytes.

## Why eight slots are safe

The [decoder](../../../src/packed.rs) looks at a fresh `uint32` vector
and a 9–15-byte payload. If the first eight bytes have no adjacent
continuation bits, at least four integers have ended. Byte seven or
eight ends an integer, leaving at most eight bytes. A final terminator
therefore guarantees at least one more complete integer, even if its
encoding uses extra bytes. Five ordinary pushes would already have
grown the vector to eight slots. Reserving eight up front skips the
first allocation and preserves capacity for later appends.

Existing storage, long payloads and unfinished tails follow the previous
path. The scalar decoder still handles values and errors. The
[exhaustive test](../../../src/packed/wire_tests.rs) compares all 65,535
continuation patterns up to 15 bytes with ordinary pushes, including
the partial result on error. The [generated test](../../../tests/repeated_storage.rs)
checks shared and copied input, later edits and normalized output.

## Replay the measurements

```sh
study=docs/evidence/sx-record-counts
python3 -B "$study/report.py"
python3 -B "$study/report.py" --times cpu1-times.jsonl
python3 -B "$study/sx.py" "$study/sx.jsonl"
```

Each cell lists **[before](base.json) / [after](trial.json) / [Prost](prost.json)**.
The separate allocation build counts requests, including reallocations,
and cumulative requested bytes. Callgrind counts instructions inside
the operation over eight samples. [Before](base.svg) and [after](trial.svg)
show the first-read stacks.

| Work | Requests | Bytes | Instructions |
| --- | ---: | ---: | ---: |
| parse | 4,005 / 4,005 / 3,812 | 551,776 / 551,776 / 353,689 | 3,204,095 / 3,204,095 / 3,320,283 |
| first | 1,742 / 1,025 / 0 | 40,672 / 29,200 / 0 | 1,026,654 / 631,926 / 41,832 |
| second | 0 / 0 / 0 | 0 / 0 / 0 | 54,647 / 54,647 / 41,832 |
| read | 5,747 / 5,030 / 3,812 | 592,448 / 580,976 / 353,689 | 4,378,117 / 3,985,035 / 3,362,093 |
| forward | 7,536 / 6,819 / 3,826 | 866,777 / 855,305 / 607,618 | 5,643,365 / 5,375,441 / 4,655,883 |
| edit | 8,132 / 7,415 / 4,226 | 890,041 / 878,569 / 626,818 | 6,027,913 / 5,671,678 / 4,915,463 |
| numbers | 7 / 7 / 27 | 5,672 / 5,672 / 15,248 | 4,211 / 4,211 / 49,550 |
| small | 1 / 1 / 1 | 72 / 72 / 25 | 925 / 925 / 1,023 |

`RawVec::grow_one` accounted for 63% of the original first-read
instructions, including its callees. That fell to 10% with the
reservation. Explicit reserve calls also take work. Across **all**
stacks, first-read instructions fell 38% and parse plus read fell 9%.
A second read allocates nothing in either version. Parsing alone,
the second read, `Numbers` and `Small` kept identical instruction and
allocation counts. Running the three profiles in reverse order
reproduced every count.

## CPU time and latency

Each cell again shows **before / after / Prost**, in nanoseconds.
[Six blocks](times.jsonl) rotate the three implementations through both orders
on CPU 2 of an AMD EPYC 9V74 Linux host with a four-CPU quota.
We used Rust 1.100.0, protoc 35.1 and Valgrind 3.24.0. Each entry
is the median of the six block means for process CPU time or the
median of the six block percentiles for elapsed time. The CPU change
in the replay uses the median **paired** ratio.

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 467,786 / 422,210 / 359,198 | 320,482 / 307,858 / 269,705 | 2,322,738 / 2,256,895 / 1,450,138 |
| first | 99,390 / 51,233 / 4,185 | 71,097 / 42,679 / 2,378 | 531,914 / 158,138 / 16,019 |
| second | 6,871 / 5,126 / 4,207 | 3,771 / 3,821 / 2,174 | 23,600 / 16,606 / 13,580 |
| read | 511,071 / 408,166 / 362,643 | 337,922 / 310,742 / 275,895 | 2,002,592 / 2,326,674 / 1,335,400 |
| forward | 670,943 / 580,140 / 578,476 | 518,418 / 473,461 / 392,089 | 2,416,270 / 2,244,421 / 2,436,765 |
| edit | 826,203 / 681,038 / 546,313 | 519,260 / 477,276 / 429,910 | 3,391,764 / 2,593,650 / 1,346,337 |
| numbers | 446 / 378 / 4,352 | 294 / 293 / 3,088 | 3,158 / 1,185 / 22,902 |
| small | 97 / 100 / 117 | 71 / 70 / 72 | 851 / 615 / 1,010 |

The first six rows use 201 independent `Large` messages per block
and implementation. Both libraries parse a byte slice into an owned
message. We use each library's normal validation and generated APIs.

- `parse` includes destruction. `read` adds a sum over every count.
- `first` and `second` time just the sum on a freshly parsed message,
  with one previous sum for `second`. Setup and teardown are outside
  both windows. Prost has already decoded its vectors here.
- `forward` parses and writes a fresh `Vec::new()` without reading
  fields. `edit` parses, sums, appends 99 to every array and writes
  a fresh vector. Both include destruction.
- `numbers` and `small` are parse controls. Each block has 401 batches
  of 16 or 256 messages respectively. Their percentiles describe
  normalized batches. Only `Large` measures individual operations.

### Sensitivity to the CPU

Repeating all six blocks on [CPU 1](cpu1-times.jsonl) gave the following
results. Both sets completed without additional CPU quota throttling.

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 493,290 / 548,597 / 414,219 | 337,742 / 350,285 / 306,886 | 2,491,226 / 2,251,636 / 2,073,623 |
| first | 121,188 / 82,646 / 4,520 | 72,208 / 44,928 / 2,619 | 881,098 / 585,358 / 12,394 |
| second | 9,357 / 6,854 / 4,793 | 3,876 / 3,906 / 2,208 | 27,637 / 18,853 / 6,179 |
| read | 567,197 / 535,996 / 487,587 | 422,199 / 379,190 / 340,080 | 2,627,054 / 2,050,116 / 2,302,728 |
| forward | 786,668 / 743,465 / 707,930 | 605,284 / 538,723 / 520,962 | 2,491,152 / 2,476,998 / 2,474,797 |
| edit | 966,463 / 899,822 / 667,587 | 727,756 / 738,468 / 513,672 | 3,506,314 / 3,104,408 / 2,708,712 |
| numbers | 517 / 491 / 6,070 | 293 / 294 / 3,094 | 3,574 / 2,442 / 56,936 |
| small | 131 / 137 / 120 | 71 / 71 / 72 | 1,619 / 1,581 / 1,358 |

The first read took less CPU in all 12 paired blocks. The median
reduction was 39.6% on CPU 2 and 37.6% on CPU 1. Parse plus read took
less CPU in 9 of 12 blocks, with median reductions of 11.6% and 8.0%.
Its p99 rose from 2.00 to 2.33 ms on CPU 2 and fell from 2.63 to
2.05 ms on CPU 1. Even unchanged controls moved between blocks.
These runs support a reduction in work. They leave tail latency open.

### What the SX adapter measures

The [unmodified adapter](../../../bench/sx/README.md#include-the-cost-of-reading-packed-values)
also ran `--packed` on CPU 2 with and without `--prost`. This additional
control includes parsing, summing and destruction. Each of [three
runs](sx.jsonl) reports the median of 15 batches of about 100 ms each.

| Median per message | Before | After | Prost 0.14.6 |
| --- | ---: | ---: | ---: |
| Large | 517.18 µs | 416.76 µs | **354.99 µs** |
| Numbers | 4.59 µs | **3.83 µs** | 4.11 µs |

Prost still led on `Large` by median. The new build beat Prost in
two of three repeats for each fixture. `Numbers` uses longer runs
outside the changed path. Treat shifts there as host variation.
These controls add work beyond the ten standard SX codec cases.
The SX runtime, upb, C++, Go and the gRPC endpoints remain separate
[comparisons](../../gap-audit.md#sx-benchmark-coverage).

### What to try next

Forwarding `Large` without reading it costs 6,819 requests, against
3,826 for Prost. PK-33a should profile the first encode and test whether
a canonical `uint32` payload can pass through without building both a
value vector and a new byte vector. Overlong encodings and values
narrowed from 64 bits must still normalize. Test shared input, edits
and repeated writes before adopting any reuse.

## Correctness and regression checks

The fresh [Google v35.1 run](conformance.json) at `1d10c08` passed
5,631 binary and JSON cases plus 909 text cases in each of two required
passes and one recommended pass through Edition 2023. All 19 upstream
Rust suites and one local suite passed. Rust 1.85 and 1.100 passed
230 library, 68 repeated-storage and 71 runtime tests each.
The default-feature run also passed 13 generated consumer tests,
including fresh offline resolution. The following commands cover the
affected functionality from the repository root with the prerequisites
in the [conformance script](../../../scripts/conformance.sh).

```sh
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo test --locked -p pbrs --test codegen_compat
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
NPROC=2 ./scripts/conformance.sh
PROTOC="$PWD/target/conformance-build/protoc" bash scripts/test-rust-out-shared.sh --offline
```

The repository's [baseline](base-guard.json) and [candidate](trial-guard.json)
compare three existing 256-item controls. Allocation calls, requested
bytes and syscall counts matched. Callgrind instruction counts changed
by less than 0.01%. Rerun from each checkout in order with the same
absolute `work` directory.

```sh
cells=codec.pbrs.packed_256_owned_decode,codec.pbrs.packed_256_parse_touch,codec.pbrs.unpacked_256_owned_decode
# At 127c530
./scripts/devloop.sh --iters 300 --repeats 3 --cells "$cells" --out "$work/base-guard.json"
# At 1d10c08
./scripts/devloop.sh --iters 300 --repeats 3 --cells "$cells" --baseline "$work/base-guard.json" --out "$work/trial-guard.json"
```

Revert the reservation if it changes values, capacity, normalization
or errors, or a repeatable primary instruction or allocation regression
above 1% appears in these controls or the [target cases](base.json).
The targeted first read clears the [2% threshold](../../plan/world-class/README.md)
on both measures. Broader performance and conformance goals remain open.

## Run a fresh comparison

Start at the repository root with the [pinned SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
through the `SX_GRPC_DIR` export. These commands require Linux,
Valgrind with Callgrind, Rust, protoc and Python. Set `cpu` to an
available CPU. Run the timings without other builds on that core.
[Fixture provenance](../sx-codec/README.md#reproduce-and-interpret)
covers the restrictions on direct access to SX and the hash checks.

```sh
set -euo pipefail
study="$PWD/docs/evidence/sx-record-counts"
work=$(mktemp -d)
cpu=2
export CARGO_TARGET_DIR="$work/target"
for label in base trial; do
  rev=127c5306098a456463b964bc29d78b74b2420360
  if [ "$label" = trial ]; then rev=1d10c088ddbe08e3b99d23b1950273bd1b711f1b; fi
  git worktree add --detach "$work/src-$label" "$rev"
  (
    cd "$work/src-$label"
    cargo build --locked --release --manifest-path bench/sx/Cargo.toml
    mkdir "$work/$label"
    cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$work/$label/"
    bash "$study/build.sh" "$work/$label"
  )
done
(
  cd "$work"
  for label in base trial; do
    python3 -B "$study/measure.py" profile "$label" pbrs
    cp "$label/pbrs.json" "$label.json"
    python3 -B "$study/flame.py" "$label/pbrs-first.cg"
  done
  python3 -B "$study/measure.py" profile base prost
  cp base/prost.json prost.json
  taskset -c "$cpu" python3 -B "$study/measure.py" pair base trial times.jsonl
  taskset -c "$cpu" python3 -B "$study/sx.py" --collect sx.jsonl
  python3 -B "$study/report.py" .
  # Optional repeat on a second available CPU, here CPU 1
  taskset -c 1 python3 -B "$study/measure.py" pair base trial cpu1-times.jsonl
  python3 -B "$study/report.py" . --times cpu1-times.jsonl
)
git worktree remove "$work/src-base"
git worktree remove "$work/src-trial"
```

[build.sh](build.sh) copies the pinned consumer and proof counters
into the temporary target directory. Only that copy enables the allocator
or uses `libc` for process CPU time. Its [preflight](probe.rs) checks
the original inputs, ordered values and identical edited bytes.
[measure.py](measure.py) leaves the raw Callgrind profiles under
`$work/base` and `$work/trial`. The [binary hashes](hashes.txt)
identify the builds used here and can differ on another machine.
