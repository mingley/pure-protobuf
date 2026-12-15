# Where time and memory go in SX Strings

**December 15, 2026 · local dev-loop · [Replay](#reproduce) · [Retention](#what-stays-live) · [Next test](#next-test)**

The standard SX driver put pbrs just **1.05× ahead of Prost 0.14.6**
on `Strings` decode in both orders. The generated pbrs decoder made
45 fewer allocation requests. With all 128 strings alive it held
**2,578 more heap bytes**. Copying the first string out and dropping
the message left **49 bytes** in either implementation.

## Standard SX recheck

At [`6b2507e`](https://github.com/mingley/pure-protobuf/commit/6b2507e4bfe7bcac409150637ca96e5a909685a9)
the runtime, adapter and lockfiles match [`a38798e`](../sx-string-storage/README.md).
The [same binaries](../sx-string-storage/hashes.txt) ran again in reverse
session order. The table covers the three smallest decode leads. Times
are medians of three repeats in ns per message.

| Decode | [Prost first](prost-first.jsonl) pbrs / Prost | Ratio | [pbrs first](pbrs-first.jsonl) pbrs / Prost | Ratio |
| --- | ---: | ---: | ---: | ---: |
| Strings | 4,611.81 / 4,840.93 | 1.050× | 4,523.38 / 4,762.37 | 1.053× |
| Large | 232,256.58 / 263,499.37 | 1.135× | 221,408.86 / 252,209.99 | 1.139× |
| Nested | 646.83 / 752.49 | 1.163× | 630.86 / 719.73 | 1.141× |

pbrs led all 60 paired repeats again. Only `Numbers` cleared 3×
in both directions. These repeated runs cover two Rust drivers on one
shared host. They leave [the wider SX comparison](../../gap-audit.md#sx-benchmark-coverage)
open.

## What stays live

The 4,523-byte SX input contains 4,267 bytes of text. These are heap
bytes requested from the allocator, excluding stack values, allocator
overhead and fragmentation. The [separate retention probe](live.jsonl)
charges any input buffer still held by the parsed message.

| Original SX input | pbrs | Prost |
| --- | ---: | ---: |
| Decode requests | 89 | 134 |
| Cumulative bytes requested | 9,969 | 10,367 |
| Full message after dropping the input owner | 9,969 | 7,391 |
| First string in place, 127 siblings replaced with empty values | 6,217 | 3,121 |
| First string copied out, message dropped | 49 | 49 |
| Detached string dropped | 0 | 0 |

- pbrs reserves 128 × 48-byte slots plus a 24-byte vector header.
  The 41 shortest values fit inline. The remaining 87 strings are
  sparse relative to the frame, so their individual copies take
  3,801 bytes. That gives 2 + 87 requests and 6,168 + 3,801 bytes.
- Prost grows a vector of 24-byte entries through six capacities from
  4 to 128. This requests 6,048 bytes cumulatively and leaves 3,072
  bytes live. The 128 payloads request 4,319 bytes, including 52 bytes
  of spare capacity across 14 short strings. The totals are
  6 + 128 requests and 6,048 + 4,319 bytes.
- A clone requested 9,969 bytes for pbrs and 7,339 for Prost. The
  latter can reserve all 128 slots at once and copy the payloads at
  their actual lengths. Both source types gave the same counts.

### One byte across the retention threshold

Each control contains 36 strings of 25 bytes. A final string of 50 or
51 bytes puts the whole frame at 1,024 or 1,025 bytes. The
[retention policy](../pk15-thresholds.md) switches to exact copies
above 1 KiB when each field occupies less than a quarter of the frame.
Emptying siblings releases their payloads but keeps all 37 slots.
Copying the first field out allows the 25-byte `ProtoString` to fit inline.

| Input | pbrs decode requests | Full bytes | One populated slot | Detached first |
| --- | ---: | ---: | ---: | ---: |
| 1,024 bytes, slice | 3 | 2,840 | 2,840 | 0 |
| 1,024 bytes, shared | 2 | 2,848 | 2,848 | 0 |
| 1,025 bytes, either | 39 | 2,751 | 1,825 | 0 |

Prost took 42 requests on both frames. The corresponding live counts
were 2,486 or 2,487 bytes, then 1,561 bytes, then 25 bytes. These
counts also held when each field ended with `東`.

## Costs by operation

Median process CPU in ns per operation on the original SX frame.
The [raw pairs](times.jsonl) also contain wall p50 and p99. Both
implementations start with a caller-owned slice or clone a shared
`Bytes` handle. Timed runs keep the input owner and a warm, parsed
message alive. The retention probe above starts fresh.

| Operation | Slice pbrs / Prost | Shared pbrs / Prost |
| --- | ---: | ---: |
| Parse and drop | 4,557 / 4,745 | 4,584 / 4,615 |
| Parse, sum every byte and drop | 5,328 / 5,520 | 5,525 / 5,471 |
| Clone a parsed message and drop the clone | 2,278 / 2,962 | 2,323 / 3,077 |
| Write a parsed message into a reused buffer | 603 / 768 | 618 / 785 |
| Parse, set the first string to `updated` and write | 5,287 / 5,554 | 5,385 / 5,487 |
| Parse, detach the first string, drop both | 4,767 / 4,740 | 4,697 / 4,702 |

Prost reused the first string's capacity on edit. Detaching used
`ProtoString::from_bytes` or `String::clone`. With a slice, detaching
and dropping took **15,764 vs 10,390 ns at batch p99**. The largest
consistent CPU loss here was cloning the sparse control. At 1,025
bytes, pbrs lost all 12 slice pairs on both ASCII (833 vs 495 ns)
and multibyte text (851 vs 483 ns). Reducing validation work during
parse leaves this clone cost intact.

### Separating checks, storage and copying

Of [62,729 instructions](sx-slice-drop-pbrs.svg) per parse and drop
on a slice, `LazyStr::from_parse_span` accounted for 39,471, including
15,455 in `from_utf8`. [Prost](sx-slice-drop-prost.svg) used 69,488,
including 15,753 in `from_utf8`. The [isolated controls](probe.rs)
reuse the original field boundaries.

| Control | CPU ns pbrs / Prost | Requests pbrs / Prost | Requested bytes pbrs / Prost |
| --- | ---: | ---: | ---: |
| Check fields individually | 1,502 / 1,719 | 0 / 0 | 0 / 0 |
| Grow the repeated container with empty slots | 925 / 917 | 2 / 6 | 6,168 / 6,048 |
| Copy the heap payloads into byte vectors | 1,130 / 2,343 | 87 / 128 | 3,801 / 4,319 |
| Check the entire run once | 166 / 494 | 0 / 0 | 0 / 0 |

The first three controls reproduce the [allocation totals](costs.jsonl)
exactly. CPU and instructions do **not** add up that way. The slots
control reserves the known count for pbrs. The copies control excludes
the outer vector and models the sparse copy policy. The last row is
a separate validation experiment using `require_utf8` and `str::from_utf8`
on the same contiguous bytes, including the intervening headers.

## Next test

The [experimental patch](candidate.patch) lives only in this evidence
directory. For at least eight consecutive checked strings with one-byte
tags and one-byte lengths after the first payload, it validates the run
once. Each intervening tag and length is ASCII, so a partial character
cannot continue into the next field. Removing those separators could
incorrectly accept a split character. Failed validation falls back to
the ordinary merge loop before appending any value. That keeps the
valid prefix and stops the cursor at the failing field.

| SX parse and drop | Original → prototype CPU ns | Instructions | Single-message p50 ns | Single-message p99 ns |
| --- | ---: | ---: | ---: | ---: |
| Slice | 4,665 → 3,359 | 62,729 → 46,138 | 4,262 → 3,075 | 7,902 → 4,913 |
| Shared | 4,723 → 3,361 | 63,794 → 47,377 | 4,256 → 3,125 | 7,346 → 5,088 |

CPU fell in all 12 [batch pairs](trial/times.jsonl) on each input.
The [profile](trial/sx-slice-drop-trial.svg) shows less parsing work.
Across [84 cells](trial/costs.jsonl) the 56 that decode used at least
2% fewer instructions. The 28 clone and write counts stayed flat.
Requests, requested bytes and [all 14 retention checks](trial/live.jsonl)
matched. These comparisons use the unchanged pbrs binary as the peer.

**Hold the patch.** On the sparse ASCII slice, batch p99 rose from
3,086 to 3,988 ns. In [a second pass timing individual messages](trial/single.jsonl),
the median p99 also rose, from 1,478 to 1,582 ns, although the prototype
won 7 of 12 pairs. Dense multibyte slice CPU rose from 1,057 to 1,083 ns
in that pass. In the [separate comparison with Prost](single.jsonl),
the shipping parser took 8,012 vs 7,957 ns at p99 on the SX slice.

PK-33g should test a narrower gate for long runs and check short and
mixed inputs. Require safe bounds even for direct helper calls, unchanged
error and retention behavior, regenerated consumer compatibility, Google
conformance and the [dev-loop gates](../../benchmark-contract.md).
Reject any allocation or retention increase, a repeatable tail regression,
a control instruction increase above 1% or a target saving below 2%.
Measure sparse clone costs separately.

## Reproduce

Replay from the repository root with Python 3.10+. Each row lists the
first driver's metrics, the second driver's metrics and paired wins for
CPU, p50 and p99. Ratios in the standard SX table use Prost time divided
by pbrs time.

```sh
d=docs/evidence/sx-strings-decode
for order in prost pbrs; do
    python3 -B bench/sx/report.py "$d/$order-first.jsonl"
done
python3 -B "$d/measure.py"
python3 -B "$d/measure.py" --single
python3 -B "$d/measure.py" --trial
python3 -B "$d/measure.py" --trial --single
```

For fresh measurements set `SX_GRPC_DIR` to the absolute path to
[the pinned SX tree](../../../bench/sx/README.md#compare-the-rust-codecs)
and follow the [standard driver instructions](../sx-string-storage/README.md#reproduce)
at `6b2507e` with Prost first, then pbrs first. This host used the
[reconstructed fixtures and drivers](../sx-codec/README.md#reproduce-and-interpret).
Check the [fixture hashes](../../../bench/sx/fixtures.sha256) against
a direct checkout before any upstream submission. No native SX driver
or RPC is scored here.

Run the probes on Linux with Bash, Git, CPU 0 available, Rust, `protoc`
and Valgrind. The [build](prepare.sh) extracts the pinned code and
builds the same generated SX consumer for each variant.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-strings-decode"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
bash "$d/prepare.sh" "$work"
for role in original candidate; do
    dest="$work"
    args=()
    if [[ $role == candidate ]]; then
        dest="$work/trial"
        args=(--trial)
    fi
    PBRS_SRC="$work/$role" bash "$work/build.sh" "$dest"
    bash "$d/merge.sh" "$work/$role"
    python3 -B "$d/measure.py" "${args[@]}" profile "$dest"
    taskset -c 0 python3 -B "$d/measure.py" "${args[@]}" pair "$dest"
    python3 -B "$d/measure.py" "${args[@]}" "$dest"
done
(cd "$work" && sha256sum count time trial/count trial/time)
for trace in "$work"/sx-slice-drop-*.cg "$work/trial/sx-slice-drop-trial.cg"; do
    python3 -B "$work/flame.py" "$trace"
done
taskset -c 0 python3 -B "$d/measure.py" --single pair "$work"
taskset -c 0 python3 -B "$d/measure.py" --trial --single pair "$work/trial"
python3 -B "$d/measure.py" --single "$work"
python3 -B "$d/measure.py" --trial --single "$work/trial"
```

- The original contains 16 multibyte strings. Controls replace each
  payload with ASCII of the same length or end it in `東` wherever
  three bytes fit. The [preflight](probe.rs) checks both generated
  decoders, owners, edits and canonical output, including rejecting an
  invalid final byte in each of 532 fields across seven fixtures.
  The [merge consumer](merge.rs) tests 2,070 additional sequences
  per build, including 7, 8 and 9 values, zero and long fields, overlong
  encodings and invalid UTF-8 in each position.
- [Separate binaries](hashes.txt) recorded allocation requests over four
  batches and instructions over eight with Callgrind collecting inside
  `record_window`. Each timed process took 401 batches of four messages
  for SX and its variants, or 12 for the 1,024 and 1,025 byte controls.
  The single-message pass took 10,001 individual samples per process.
- Each cell ran in 12 pairs with six in each order. CPU is the median
  process time per operation. Wall p50 and p99 are medians of process
  percentiles, with batch times divided by batch size. Timings include
  loop and clock overhead. The shared AMD EPYC 9V74 host ran Linux
  6.18.64, Rust 1.100.0, `protoc` 35.1 and Valgrind 3.24.0.
  The cgroup throttle counter stayed flat across the timed runs.
