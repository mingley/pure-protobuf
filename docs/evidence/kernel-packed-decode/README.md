# Parsing packed fields with Google-generated Rust bindings

**December 16, 2026 · local measurement.** The new decoder used less CPU
than the previous Rust kernel in all 24 pairs for each large input below. C upb still led on fixed
integers and mixed data. On 256 booleans, Rust used less than half of C
upb’s CPU in 22 of 24 pairs.

[Original `c1637bc`](https://github.com/mingley/pure-protobuf/commit/c1637bccf34338f8907bb07937c2f8c1c10655c4) · [Decoder `96a1c6a`](https://github.com/mingley/pure-protobuf/commit/96a1c6a2a44a013545f5693fcf50dea7bf4a618d) · [Focused results](focus/timing.jsonl) · [All 21 cases](timing.jsonl)

## CPU per fresh parse and drop

The focused run gives median process CPU nanoseconds per operation.
Ratios are medians of within-block ratios. Above 1 favors the revised
decoder. Both readers create a fresh message and release its storage
after exposing the parsed result to an optimization barrier.

| Message | Original Rust | Revised Rust | C upb 35.1 | Original / revised | C upb / revised |
| --- | ---: | ---: | ---: | ---: | ---: |
| 256 fixed32 | 1,217 | 244 | 93 | 4.80× | 0.37× |
| 256 fixed64 | 1,220 | 284 | 105 | 4.34× | 0.36× |
| 256 booleans | 1,005 | 242 | 576 | 4.01× | 2.33× |
| Mixed | 10,027 | 1,597 | 987 | 6.13× | 0.62× |

During the full run the cgroup throttle count increased from
[12,188](pre) to [12,298](post). All four large cases improved by 4.32–5.96×
over the original kernel. On booleans the C upb / Rust median was 2.31×,
with 19 of 24 pairs at least 2×. A second run covered these four inputs
and four small controls with no increase in throttles
([start](focus/pre), [end](focus/post)). Small controls had mixed CPU results.
The two-long-integer case cost 1.5% more CPU in the second run and 0.4%
more in the first. Identical binaries also varied by this much.
One shared host does not establish a general ranking.

## What changed

The [Rust consumer](read.rs) calls `Batch::parse` on [generated
bindings](../kernel-packed/packed.proto). The [C consumer](read.c) uses
the same MiniDescriptor, required-field checks and a fresh arena.
The mixed message holds 256 of each fixed type and booleans, a scalar,
three varints and a bytes field. Both implementations reproduce all
[72 canonical inputs](../kernel-packed/cases.py) byte for byte.

The decoder borrows the repeated field once. Fixed-width runs can grow
the vector once and convert complete little-endian chunks directly.
A truncated tail preserves the already decoded prefix. For boolean
runs where all bytes have their high bit clear, each byte completes one
varint. Other encodings use the existing varint reader.

| Input | Instructions before → after | Allocation requests | Requested bytes |
| --- | ---: | ---: | ---: |
| 256 fixed32 | 19,591 → 4,714 | 13 → 7 | 8,610 → 4,578 |
| 256 fixed64 | 20,369 → 4,724 | 13 → 7 | 8,610 → 4,578 |
| 256 booleans | 17,581 → 3,775 | 13 → 7 | 8,610 → 4,578 |
| Mixed | 139,110 → 27,009 | 67 → 25 | 58,070 → 29,846 |

[Before](base.jsonl) · [After](fast.jsonl) · Mixed profiles
[before](base.svg) and [after](fast.svg) · [Split runs](split.txt)

Callgrind counts eight calls. A single boolean had the largest control
increase at 0.19%. The allocator counts four calls separately. The
decoder keeps geometric capacity growth across repeated wire runs.
For example, an initial seven values leave room for an eighth. All 189
two-run inputs reproduced the canonical output with equal or lower
allocation counts and requested bytes. Each split row contains the
field number, both run lengths, then requests, bytes and frees for
the original and revised kernels across four parses.

## Reproduce

From the repository root, Python 3.10+ can validate the saved results.

```sh
d=docs/evidence/kernel-packed-decode
python3 -B "$d/check.py"
python3 -B "$d/timing.py"
python3 -B "$d/timing.py" --focus "$d/focus"
```

For a fresh capture use the [pinned C archive and setup](../kernel-packed/README.md#replay)
and run `bash "$d/replay.sh"`. Add `--check` to skip timings. The
[build](build.sh) changes only `src/runtime/decode.rs`. The probe uses
pbrs without default features. Each input runs in all 24 orders of the
original, the same executable again, the revised kernel and C upb.
Each process warms up 16 batches, then records CPU over 256 batches
and wall p50 and p99 of batch durations. The [report](timing.py)
normalizes times by count. Batch percentiles measure variation between
batches. Single-operation latency, field reads, reusing a message,
other architectures and dedicated-host results remain open.

This run used Linux x86-64, CPU 4 on AMD EPYC 9V74, Rust 1.100.0,
GCC 14.2, glibc 2.41, protoc 35.1 and Valgrind 3.24.0.

## Integrated conformance

[Google v35.1 runner summary](conformance.json) at `a1ee165` with both
kernel changes and the regenerated bindings, from `bash scripts/conformance.sh`.
Each of two required runs and one recommended run passed 5,631 binary and
JSON cases and 909 text cases without skips. The pinned runner covers
through Edition 2023. These checks exercise the native conformance program.
The unmodified Google Rust program has [separate coverage](../../gap-audit.md#google-generated-protobuf-kernel).
