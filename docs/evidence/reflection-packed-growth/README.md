# Reading repeated numbers with DynamicMessage

For a packed list of **256 fixed32 values or doubles**, parsing and
dropping the message took about **3.03 µs** of CPU time with pbrs
and **4.15 µs** with prost-reflect 0.16.5. Each pbrs list needed
three allocation requests, down from nine. Update the runtime to use
the new reader with existing descriptors. [Reuse the descriptor pool](../reflection-packed-read/README.md)
to avoid rebuilding field tables on each read.

**December 15, 2026 · local dev-loop ·
[`41f60ce`](https://github.com/mingley/pure-protobuf/commit/41f60cef92694676a1109f8398358468af7a2dba)
→ [`421fa3b`](https://github.com/mingley/pure-protobuf/commit/421fa3b3b8279f04d677e4d92de867a7ea6c0c22).**
pbrs used less CPU than prost-reflect in all 12 blocks on nine inputs,
more in every block on one and less in some blocks on seven. No case reached a median 3×.
These results cover runtime descriptors. See the
[generated bindings and gRPC comparisons](../../benchmarks.md) separately.

## All 17 inputs

Each row shows median CPU nanoseconds per message across 12 blocks.
The p50 and p99 columns are median elapsed percentiles in ns,
new pbrs first. The last column is the median paired CPU ratio.
A ratio above 1 favors pbrs. [Print all metrics](#repeat-the-measurements).

| Input | Prior pbrs CPU | New pbrs CPU | prost-reflect CPU | p50 | p99 | Peer / new |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty | 49 | 51 | 17 | 70 / 40 | 100 / 51 | 0.348× |
| One ID | 107 | 108 | 101 | 120 / 120 | 175 / 140 | 0.939× |
| 16 IDs | 377 | 368 | 388 | 361 / 391 | 426 / 421 | 1.064× |
| 256 IDs | 3765 | 3487 | 4576 | 3345 / 4331 | 4802 / 6195 | 1.316× |
| Two packed runs | 3790 | 3442 | 4589 | 3355 / 4397 | 3896 / 6534 | 1.320× |
| Packed then unpacked | 4883 | 4561 | 8635 | 4416 / 8298 | 6845 / 20782 | 1.900× |
| One tag per ID | 6040 | 5722 | 12895 | 5514 / 12203 | 10190 / 28908 | 2.259× |
| Mixed varint widths | 3987 | 3659 | 4678 | 3556 / 4502 | 3760 / 7486 | 1.277× |
| 256 negative ones | 4505 | 4219 | 5160 | 4086 / 4852 | 4747 / 8202 | 1.235× |
| 256 fixed32 | 3715 | 3031 | 4153 | 2960 / 4046 | 3300 / 4392 | 1.369× |
| 256 doubles | 3712 | 3028 | 4152 | 2955 / 3986 | 3365 / 4787 | 1.362× |
| Zigzag | 3686 | 3418 | 4482 | 3340 / 4346 | 4162 / 4872 | 1.311× |
| Bool | 3712 | 3412 | 4345 | 3300 / 4196 | 3696 / 4616 | 1.273× |
| Unpacked by schema | 6010 | 5696 | 13380 | 5488 / 12709 | 8352 / 27712 | 2.360× |
| Scalar and label | 180 | 167 | 159 | 180 / 161 | 216 / 201 | 0.942× |
| Several fields | 516 | 496 | 524 | 491 / 531 | 541 / 590 | 1.067× |
| Nested child | 402 | 402 | 369 | 411 / 371 | 461 / 430 | 0.929× |

Both fixed-width inputs used less CPU than the prior reader and
prost-reflect in every block. Their p99 beat the peer in 10 of 12 blocks.
For unpacked IDs, CPU fell from 6,040 to 5,722 ns. Tail latency was
mixed. For 256 packed IDs, p99 rose from 4,196 to 4,802 ns, and for
one tag per ID it rose from 9,640 to 10,190 ns.

**Small messages remain the clearest loss.** An empty read went from 49
to 51 ns, versus 17 ns for the peer. Its Callgrind count held at 557 instructions.
PK-18x will measure how much of that goes to finding the parse table
and check that an empty message still validates required fields.

## How the reader changed

The [previous decoder](../reflection-packed-insert/README.md) already
looked up a list once per packed run. Its 256 fixed32 values still
required nine allocation requests. We tested whether the width and the
actual field bytes could tell us how much space to reserve.

Reserving alone reduced growth but slowed unpacked IDs in a second
CPU check. The [revised reader](../../../src/table.rs) uses the same
scalar conversions for packed and unpacked numbers. Reading a number now
needs just its kind, the input slice and a cursor. Nested messages still
use the full parse context. Closed enums still check each value.

After the first complete fixed-width value, the reader can skip
intermediate growth steps. It preserves the capacity a sequence of
pushes would reach, even when starting with a cloned list. An incomplete
tail adds nothing to the estimate. The normal decoder reports the error
after merging all complete values.

### Memory and drop

For either 256-value list, the consumer measured the following allocator
requests, including reallocations. Held bytes count live allocations in
the returned message. They exclude the input and warmed descriptor pool.

| Reader | Requests | Total bytes requested | Bytes held until drop |
| --- | ---: | ---: | ---: |
| Previous pbrs | 9 | 29,176 | 15,008 |
| New pbrs | 3 | 15,064 | 15,008 |
| prost-reflect | 8 | 29,120 | 15,008 |

The [memory probe](growth.rs) checked 72 cases, including sizes up to
4,096, fragmented lists and a merge into a clone. Comparing
[before](before/growth.csv) with [after](after/growth.csv), 56 needed
fewer requests, 16 were unchanged and none retained more memory.
Drop returned every held byte. Merging another 127 items after 129 used
no additional allocation in either version.

### Instruction profiles

On fixed32, [before](before/pbrs.svg) and [after](after/pbrs.svg)
profiles show **33,866 → 21,630** simulated instructions per message
(−36.1%). The general leaf decoder used 9,984 (29.5%). The new numeric
decoder uses 4,608 (21.3%). Doubles fell from 34,122 to 21,628 (−36.6%).
For both, the functions that drop dynamic messages, fields and values
still accounted for 5,180 self instructions. This excludes work in
allocator functions and does not isolate elapsed drop time.

Instruction counts and allocation requests stayed flat or fell on all
17 inputs. Instructions also fell on all 20 [fragmented inputs](after/segments.json)
compared with [the same inputs before](before/segments.json), including
256 separate runs of one value. The runs of five contain 260 values.

## Repeat the measurements

Print the 17 paired comparisons, including elapsed time, CPU, p50, p99,
Callgrind instructions and allocations. The script checks input hashes,
batch sizes, growth and retained bytes.

```sh
python3 -B docs/evidence/reflection-packed-growth/results.py
```

To rebuild both revisions, use Linux with Rust 1.100.0, Python 3.12,
protoc 35.1, Valgrind 3.24 and a fresh output path. Pick an available
CPU. The original run used core 4 on one AMD EPYC 9V74 virtual machine.
The visible cgroup reported no throttling during the paired measurements.

```sh
taskset -c 4 bash docs/evidence/reflection-packed-growth/rerun.sh /tmp/pbrs-growth
python3 -B docs/evidence/reflection-packed-growth/results.py /tmp/pbrs-growth/run
```

[The runner](rerun.sh) rebuilds the [same public consumer](../reflection-packed-read/probe.rs)
against both source pins. All three builds use warm descriptors, borrow
identical input slices and drop the owned message inside each timed
operation. The [paired comparison](paired.json.gz) runs the prior pbrs, new pbrs
and prost-reflect in all six orders, then repeats with the fixtures reversed. A separate build
counts allocator requests. The [before](before/data.json.gz) and
[after](after/data.json.gz) archives include both peers, tool versions,
input hashes, instruction profiles and separate two-reader timings.

## Compatibility and rollback

The public consumer checks field values, canonical output and a final
sentinel field. Both readers agree with protoc on the 17 valid inputs
and reject all three malformed inputs. The [merge test](../../../tests/dynamic.rs)
checks oversize length claims, incomplete first values and an incomplete
tail before another field. The original and updated runtimes passed all
66 dynamic tests.

```sh
cargo test --locked -p pbrs --test dynamic
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
./scripts/conformance.sh
```

[Google v35.1](conformance.json) passed two required runs and one
recommended run through Edition 2023. Each had 5,631 binary/JSON
successes and 909 text successes. This runner has no Edition 2024
cases. Local checks passed 469 focused tests and 232 reflection-only
tests on each of Rust 1.85 and 1.100, plus Clippy and offline cargo-deny.

Revert if presence, merged values or error handling changes, or if the
[local performance rule](../../plan/world-class/README.md#scoreboard)
fails on replay. Target at least a 2% instruction or allocation reduction
on each long fixed-width case with no increase over 1% in those metrics
on the 17 primary cases.
