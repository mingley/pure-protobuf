# What does SX Large cost to decode and read?

**December 15, 2026 · local dev-loop · [Replay](#replay-and-reproduce) · [Standard SX results](../sx-strings-runs/README.md#standard-sx-results)**

On the original 1,000 records, **Prost won all ten full-read p50
pairs on both inputs**. pbrs led when keeping the first record.
Holding the entire parsed message used **551,704 live heap bytes**
on a slice versus **210,265** for Prost. Copying the prefix before
the final blob accounts for over 96 KiB of avoidable work.

## Original 114,754-byte fixture

Each entry shows **pbrs / Prost 0.14.6**. Times below are microseconds
for individual operations, including destruction. The p50 wins column
counts process pairs in which pbrs had the lower median.

| Input and work | CPU | p50 | p99 | p50 wins |
| --- | ---: | ---: | ---: | ---: |
| Slice, parse and drop | 274 / 266 | 260 / 251 | 444 / 449 | 0/10 |
| Slice, read every field | 337 / 278 | 303 / 266 | 744 / 461 | 0/10 |
| Slice, keep first record | 226 / 279 | 219 / 252 | 365 / 710 | 10/10 |
| Shared, parse and drop | 257 / 280 | 243 / 258 | 400 / 448 | 10/10 |
| Shared, read every field | 320 / 282 | 296 / 271 | 1,064 / 442 | 0/10 |
| Shared, keep first record | 231 / 269 | 217 / 255 | 379 / 422 | 10/10 |

The [standard SX run](../sx-strings-runs/README.md#standard-sx-results)
reported a 1.16–1.18× lead for pbrs on slice decode. That driver
measures long batches in separate executables. The diagnostic above
uses a different executable and times each call. Even the ranking
flips on slice decode. Individual timings vary with process state,
allocation patterns and scheduling. Do not subtract rows to estimate
the cost of a clone. The [first read of packed counts](../sx-record-counts/README.md),
[forward](../sx-record-forward/README.md) and [edit](../sx-record-edit/README.md)
workloads also have separate timing boundaries.

| Input | Parse requests | Requested bytes | Live after parse | Live after read | First record alone |
| --- | ---: | ---: | ---: | ---: | ---: |
| Slice | 4,004 / 3,812 | 551,704 / 353,689 | 551,704 / 210,265 | 580,504 / 210,265 | 320 / 43 |
| Shared | 4,003 / 3,811 | 351,248 / 337,305 | 466,026 / 210,265 | 494,826 / 210,265 | 264 / 43 |

Shared input can keep the caller's buffer alive. This explains why
pbrs has more live bytes than the decoder requested on that path.

## Where does the gap start?

Take the first N records and keep the same header and 16 KiB blob.
The slice p50 lead changes direction between eight and 64 records.
The [raw timings](times.jsonl) include both orders on each input.

| Records | Slice p50 ns | Shared p50 ns | Slice live bytes |
| ---: | ---: | ---: | ---: |
| 0 | 431 / 641 | 160 / 431 | 16,560 / 16,409 |
| 1 | 596 / 841 | 291 / 591 | 17,160 / 16,900 |
| 8 | 1,692 / 2,023 | 1,332 / 1,833 | 31,776 / 17,773 |
| 64 | 12,399 / 11,111 | 12,619 / 11,372 | 60,696 / 28,393 |
| 256 | 50,256 / 42,314 | 52,179 / 44,777 | 160,752 / 65,121 |
| 1,000 | 260,470 / 250,532 | 243,160 / 258,372 | 551,704 / 210,265 |

### Record storage and decoding

[Parse profile for pbrs](sx-slice-drop-pbrs.svg) · [Prost](sx-slice-drop-prost.svg) ·
[Full read for pbrs](sx-slice-read-pbrs.svg) · [Prost](sx-slice-read-prost.svg)

- pbrs spent 67% of parse-and-drop instructions in `Record::merge_inner`
  and 27% destroying the message. Prost spent 31% merging strings and
  16% on destruction.
- Full reads took 4.25 million instructions against Prost's 3.75 million.
  The pbrs packed-value decoding stack alone took 466,148 instructions.
  Reading added 1,025 allocation requests on pbrs and zero on Prost.
- Removing all packed counts saved the most instructions among single
  record-field changes. Dropping the nested `Leaf` saved one allocation
  per record on pbrs. Prost stores that leaf inline.

Each row starts from the full fixture. Changes in wire lengths can
also affect the generated repeated-field capacity estimate and
whether strings reference a copy of a parent. The deltas overlap.

| Slice parse and drop | pbrs requests | pbrs requested bytes | Instructions, pbrs / Prost |
| --- | ---: | ---: | ---: |
| Original | 4,004 | 551,704 | 3,188,936 / 3,474,944 |
| Without names | 4,004 | 533,520 | 3,011,101 / 2,798,872 |
| Without notes | 4,004 | 458,456 | 2,802,346 / 2,794,194 |
| Without counts | 2,773 | 403,440 | 2,333,438 / 2,065,754 |
| Without leaves | 3,004 | 516,176 | 2,534,671 / 3,267,849 |
| Without blob | 4,003 | 425,360 | 3,052,117 / 3,440,682 |
| Only scalar record fields | 4 | 127,816 | 422,682 / 530,433 |
| 1,000 empty records | 4 | 239,240 | 150,859 / 229,178 |

### One extra byte in the final blob

With the same 1,000 records, [the private slice path](https://github.com/mingley/pure-protobuf/blob/d1417d4496d78481a71e4299627774afef9ef0bb/src/lazy.rs#L712-L748)
copied the entire input once the last payload exceeded 4,096 bytes.
Growing the payload by one byte raised retained heap by **98,376
bytes** and added **102,318 instructions**. The shared path retained
one additional byte. The 16 KiB SX blob starts at offset 98,370.

| Blob bytes | Slice live | Slice instructions | Shared live |
| ---: | ---: | ---: | ---: |
| 4,095 | 432,400 | 3,072,871 | 449,191 |
| 4,096 | 432,400 | 3,072,871 | 445,097 |
| 4,097 | 530,776 | 3,175,189 | 445,098 |
| 16,384 | 551,704 | 3,188,936 | 466,026 |

**Next test, PK-33i.** If a final bytes field has no backing yet,
try copying just its payload when that skips a large prefix. Keep
existing shared, already-backed and nonfinal paths. Check the 4 KiB
boundary, offset limits, the 64 KiB near-whole control, all six
record counts and the original driver. Reject a saving below 2% on
target instructions or allocated bytes, a control instruction rise
above 1%, new allocations, higher retention or a repeatable tail loss.

The source was [`d1417d4`](https://github.com/mingley/pure-protobuf/commit/d1417d4496d78481a71e4299627774afef9ef0bb).
Its runtime, generator and SX adapter match `a41a88d`. Runs used an
AMD EPYC 9V74, Linux 6.18.64, Rust 1.100.0, protoc 35.1 and Valgrind
3.24.0. CPU quota throttling did not increase during timed pairs.

## Replay and reproduce

Run the [replay](measure.py) from the repository root with Python 3.10+.

```sh
d=docs/evidence/sx-record-decode
python3 -B "$d/measure.py"
```

The report starts with live bytes and then prints per-operation totals.
The first group of columns belongs to pbrs. `Ir` counts instructions
in Callgrind. Timings are in nanoseconds. The final three columns count
pairs with lower pbrs CPU, p50 and p99.

### Collect a fresh comparison

Use Linux with CPU 0 available, Bash, Git, Valgrind, Rust and `protoc`.
Set `SX_GRPC_DIR` to the [pinned SX tree](../../../bench/sx/README.md#compare-the-rust-codecs).
These local results used [reconstructed fixtures](../sx-codec/README.md#reproduce-and-interpret).
Verify the [fixture hashes](../../../bench/sx/fixtures.sha256) against
a checkout before external use.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-record-decode"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
git worktree add --detach "$work/src" d1417d4496d78481a71e4299627774afef9ef0bb
(cd "$work/src" && bash "$d/prepare.sh" "$work/tools" && bash "$work/tools/build.sh" "$work/bench")
git worktree remove "$work/src"
(cd "$work/bench" && sha256sum time count)
python3 -B "$d/measure.py" profile "$work/bench"
for role in pbrs prost; do
    for op in drop read; do
        python3 -B "$work/tools/flame.py" "$work/bench/sx-slice-$op-$role.cg"
    done
done
taskset -c 0 python3 -B "$d/measure.py" pair "$work/bench"
python3 -B "$d/measure.py" replay "$work/bench"
```

### Measurement boundaries

The [probe](large.rs) uses the [locked SX consumer](../../../bench/sx/Cargo.toml)
and the [PK-33 sampler](../sx-record-counts/probe.rs). Both drivers
return owned messages. Slice input uses `parse` or `decode` on the
same bytes. Shared input clones an existing `Bytes` handle and calls
`parse_bytes` or `decode`. Both use the default generated field types.
Prost's blob is a `Vec<u8>`. A caller holding a pbrs shared message
may keep the source allocation live.

- `drop` includes parsing and destruction.
- `read` also consumes every field, including every byte of text and
  blob, every leaf scalar and every packed value. The checksum runs
  inside the timer. A separate preflight checks canonical bytes,
  field values, UTF-8 rejection and the saved record after dropping
  its parent.
- `keep` clones the first record before reading its counts, drops the
  message, then drops the clone. The zero-record case skips this test.
- [Allocation requests](costs.jsonl) exclude caller setup and include
  replacement allocations. The [live-byte window](live.jsonl) starts
  before creating a fresh shared owner, drops that owner after parsing
  and subtracts freed or replaced blocks. It measures the untouched
  message, a fresh fully read message and the first record alone.
  Both windows return to zero after destruction. These totals exclude
  stack values, allocator overhead and spare pages.
- Separate [binaries](hashes.txt) measure allocations over four fresh
  messages and timing without allocation counters. Callgrind covers
  eight operations per case. [Ten process pairs](times.jsonl) rotate
  case order and alternate the first driver. Each process times 1,001
  single messages per record count or 201 per field-removal and size
  control. CPU is the median of process means. Wall p50 and p99 are
  medians of process percentiles. Short controls have few tail samples.
  Use them for diagnosis only.
