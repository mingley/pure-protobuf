# Writing a message with empty collection fields

A message with 256 fixed32 values used **127 ns of CPU** per write,
down from 144 ns. C upb used 131 ns. The largest gap here is on the
mixed input, where C upb used 858 ns to Rust's 1,103 ns.

[Before · `2f75b7a`](https://github.com/mingley/pure-protobuf/tree/2f75b7a57c42e80085072546963e6cc5d0798a47) ·
[After · `fc37454`](https://github.com/mingley/pure-protobuf/commit/fc374543f20730088cb8b92a242a9b6b9cf033dc) ·
[Paired CPU samples](peers.jsonl) · [All operations](../../../benchmarks/README.md#google-wire-kernel)

## Google-generated Rust vs C upb 35.1

Each time is median process CPU in ns for a fresh write of an already
parsed [Batch](../../kernel-packed/packed.proto). The two stock columns
use the same executable. Each row includes all 24 orders of the four
processes. Above 1× favors Rust. The ratio and its bootstrap 95% interval
use paired C / revised Rust times. The last column counts individual pairs.

| Input | Stock | Stock again | Revised | C upb | Ratio [95% interval] | ≥2× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 fixed32 | 144.21 | 142.13 | 127.08 | 130.52 | 1.030 [0.999–1.044] | 0/24 |
| 256 fixed64 | 206.83 | 208.54 | 162.39 | 158.42 | 0.978 [0.973–1.003] | 0/24 |
| 256 booleans | 186.41 | 186.85 | 170.70 | 302.36 | 1.772 [1.740–1.814] | 4/24 |
| Mixed, 256 per array | 1,183.91 | 1,175.84 | 1,102.60 | 858.06 | 0.786 [0.766–0.793] | 0/24 |

The [Rust](../../kernel-packed/upb-write/write.rs) and
[C](../../kernel-packed/upb-write/peer.c) drivers validate output bytes
first. Rust allocates and drops a fresh vector. C allocates and frees
a fresh destination arena. Each process warms up 8,192 times, then
writes 131,072 messages (32,768 for mixed) and checks the sum of the
lengths. Paired stock / repeat CPU medians ranged from 0.990 to 1.001×.
Neither fixed-width interval excludes parity. No input reached 2× consistently.

## Why sparse messages benefit

In this schema a single array leaves seven other collection fields empty.
The writer now skips those slots before calling the field encoder.
A populated array or map can lack a presence bit. The writer still emits
it, skips absent singular fields and appends unknowns after the known fields.

The fixed32 write fell from 2,814 to 2,546 instructions. Compare the
[old](base.svg) and [new](final.svg) Callgrind profiles. A fully populated
mixed message saved 107 out of 21,890 instructions. A
[first trial](slot-first.patch) checked the slot before testing presence.
It increased the cost of writing 64 populated scalar fields by 1.54%
([trial](scalar/slot-first.jsonl)). Checking presence first and keeping
the variable-width packing loop separate brought 12,496.5 instructions
down to 12,241.5 ([before](scalar/base.jsonl), [after](scalar/final.jsonl)).

When a packed varint field starts an empty output, the writer can reserve
space for both header and payload once the payload length is known. A
ten-byte negative integer followed by ten single-byte values now takes
three allocation requests instead of four and 52 requested bytes instead
of 60. Of [132 integer controls](ids.txt), including payloads on both
sides of the 8-byte reservation and 128-byte length boundaries, 112
saved one request. No increase in requests, bytes or frees was observed
across 72 inputs for both size and write ([before](base.jsonl),
[after](final.jsonl)), five [scalar inputs](scalar.sh) or
[139 additional writes](extra.txt). The [edit controls](../edit.rs)
include a clone, signed extrema and NaN bits.

## Controls that varied

[Wall times](timing.jsonl) cover 26 inputs, size and write separately.
Each process measures 16,384 calls, with two complete rotations of all
six stock, repeat and revised orders. The negative-first write went
from 120 to 90 ns at p50 in all three runs, including a
[second build on CPU 1](second.jsonl) and a [repeat on CPU 2](repeat.jsonl).
The dense scalar write improved twice and moved from 811 to 831 ns on
the second build. Mixed write p99 also varied. These samples establish
no tail-latency advantage.

**Size queries remain open.** The calculation and all 26 size instruction
counts were unchanged. With a clock read around each mixed-width integer
size query, p50 rose from 301 to 421 ns on CPU 2 and from 340 to 360 ns
on CPU 1. In the separate [size-only driver](../../kernel-packed/control.rs)
with 1,024 calls between timer reads, median CPU fell from 346 to 319 ns
on [CPU 2](batch-2.jsonl) and from 403 to 362 ns on [CPU 1](batch-1.jsonl).
The two drivers have different code layouts. Compare both measurement
modes in the same executable before attributing this difference to sizing.

## Reproduce

Run from the repository root. This local screen used Linux x86-64 on a
shared AMD EPYC 9V74, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.0.
Set `UPB_INCLUDE` to the `libupb` directory from the `protobuf`
4.35.1-release crate. The [script](replay.sh) checks the C sources first.

```sh
d=docs/evidence/kernel-packed-writes/sparse
python3 -B "$d/check.py"
python3 -B "$d/timing.py"
python3 -B "$d/recheck.py"
python3 -B "$d/batch.py" "$d/batch-1.jsonl"
python3 -B "$d/batch.py" "$d/batch-2.jsonl"
python3 -B docs/benchmarks/targets.py --kernel
export CPU=2 UPB_INCLUDE=/path/to/libupb
bash "$d/replay.sh" "$PWD/target/write-rebuild" --check
REBUILD="$PWD/target/write-rebuild" SECOND_CPU=1 bash "$d/replay.sh" "$PWD/target/write-screen"
```

Use new directories and quiet CPUs. Omit `REBUILD` and `SECOND_CPU`
for a single build. The [before](before.txt) and [after](after.txt)
CPU counters show no additional throttling during the peer comparison
and two control repeats. These comparisons do not establish cross-host performance.

[Native conformance](native.json) passed 6,540 checks per run through
Edition 2023. [Google-generated conformance](rust-out.json) still fails
the strict gate with the same skips and [unregistered extension](../../kernel-google-conformance-20261207/README.md)
as the previous kernel. The writer does not change field registration.
