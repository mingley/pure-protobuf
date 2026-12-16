# Parsing fixed-width fields from Google-generated Rust bindings

**December 16, 2026 · UK-07f · local measurements.** Consuming a slice
iterator by value saved **22% of instructions** when parsing 256 fixed64
values. C upb still led this workload. Rust led on 256 booleans, an
unchanged control.

[Baseline `141f243`](https://github.com/mingley/pure-protobuf/commit/141f2434e892f9ac433e24653ef02e51634e0c57) · [Decoder `c49f0fb`](https://github.com/mingley/pure-protobuf/commit/c49f0fb058e916e33559f185910699b68785391e) · [Previous study](../README.md)

## Fresh parse and drop

Each operation creates a fresh message with required-field checking,
exposes the result to an optimization barrier and drops it. The
[Rust API](../read.rs) and [C upb](../read.c) use the same generated
`Batch` descriptor. The table gives median process CPU ns per call for the
[21-case run](quiet/timing.jsonl). Ratios are medians of paired times.
Each ratio column shows this run and the [eight-case repeat](quiet/focus/timing.jsonl).

| Values | Prior Rust | Revised Rust | C upb 35.1 | Prior / revised | C / revised |
| --- | ---: | ---: | ---: | ---: | ---: |
| 256 fixed32 | 235.13 | 219.82 | 91.56 | 1.075× / 1.079× | 0.414× / 0.401× |
| 256 fixed64 | 274.56 | 222.54 | 98.85 | 1.233× / 1.251× | 0.441× / 0.441× |
| 256 booleans | 230.99 | 232.24 | 543.66 | 1.001× / 1.002× | 2.316× / 2.350× |
| Mixed | 1,585.96 | 1,475.35 | 995.36 | 1.085× / 1.070× | 0.675× / 0.666× |

The two runs saw no additional cgroup throttles.
The largest control slowdown in the 21-case run was 1.7%
on `blob` (second baseline / revised 0.989×).
The largest control slowdown in the eight-case repeat was 0.4%
on `long-pair` (second baseline / revised 1.014×). Two shorter
controls warranted [longer batches](controls/timing.jsonl). At eight
times the work per batch, scalar and blob CPU ratios versus the first
baseline were 1.000× and 1.014×. The two identical baselines themselves
differed by 1.3% for the blob. The slowdown did not repeat. These
diagnostic batches stay separate from the fixed-size target table.

A ratio above 1 favors the revised decoder. Mixed messages include 256 of each
fixed type and booleans, a scalar, three varints and a bytes field.
Each input ran in all 24 orders of four processes, including a repeat of
the baseline executable. The [timing script](../timing.py) also reports
wall p50 and p99 per batch divided by the operation count. Single-call
latency and dedicated-host performance remain unmeasured.

## Why it helps

The decoder remembers whether a partial chunk remains, then hands
`chunks_exact` directly to `Vec::extend`. The compiled decoder no longer
calls an out-of-line loop through a mutable iterator reference. Complete
values still reach the message before an error on a truncated tail.
The 256-value call used 4,724 → 3,677 instructions. Its
[`append_fixed` subtree](profile.jsonl) used 2,649 → 1,602 of them.
Mixed input profiles [before](base.svg) and [after](fast.svg).

Two costs stand out. For one fixed64 value Rust used seven
allocation requests and 2,093 instructions. With 256, [the new kernel](fast.jsonl) requested 4,578 bytes in the same
seven operations. Its [`FieldKind` slots](../../../../src/runtime/layout.rs)
occupy 16 bytes each on this build. C upb uses 8 bytes for fixed64.
Across two [length](lengths/timing.jsonl) [sweeps](repeat/lengths/timing.jsonl),
C used about 42% of Rust CPU at one value and 31% at 2,048. The latter
already improved 1.35–1.44× over the previous Rust kernel. These
results point to both setup and per-element costs. They cannot isolate
the effect of changing storage. Compare C and Rust on measured CPU.
Callgrind can count repeated byte copies in C once per byte.
The [profile](profile.py) uses eight Rust calls and 272 C calls per length,
including the C warmup.

All 72 canonical inputs retained byte agreement with C. Heap requests,
bytes and frees matched [the baseline](base.jsonl) on these and the
[189 split runs](split.txt). The largest instruction increase was 0.13%
on a one-value mixed message. [Kernel tests](../../../../tests/upb_kernel/decode.rs)
cover malformed tails, merges, bool varints and float bits.

## Replay

Run from the repository root using the [same setup](../README.md#reproduce).
Tests used CPU 0 on shared Linux x86-64 AMD EPYC 9V74, Rust 1.100.0,
protoc 35.1, GCC 14.2 and Valgrind 3.24. The generated wire checks
and all 50 kernel tests also passed with Rust 1.85.

```sh
d=docs/evidence/kernel-packed-decode/by-value
python3 -B "$d/check.py"
python3 -B "$d/../timing.py" "$d/quiet"
python3 -B "$d/../timing.py" --focus "$d/quiet/focus"
python3 -B "$d/lengths.py" "$d/lengths"
python3 -B "$d/controls.py"
bash "$d/replay.sh" --check
```

Remove `--check` to collect timings. Other same-binary runs on the shared
host encountered cgroup throttling. The first two full passes
([one](timing.jsonl), [two](repeat/timing.jsonl)) gave 1.26× and 1.25×
for 256 fixed64 values over prior Rust. A [third pass](shared/timing.jsonl)
and [its repeat](shared/focus/timing.jsonl) gave 1.24× and 1.25×.
Two more runs ([full](concurrent/timing.jsonl), [repeat](concurrent/focus/timing.jsonl))
shared CPU 0 with another benchmark. The table excludes these runs.
Check [throttling counts](throttling.json) before comparing runs.
