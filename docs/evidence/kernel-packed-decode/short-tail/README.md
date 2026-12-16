# Packed integers in Google-generated Rust bindings

**UK-07p · December 16, 2026 · local CPU time per parse and drop.**
Parsing 64 one-byte integers took **201 ns**, down from **259 ns**.
C upb took **199 ns**. At 256 values the median paired ratio was
**1.42×** C upb. C still led for short inputs.

[Earlier kernel `1179b66`](https://github.com/mingley/pure-protobuf/tree/1179b6618e3cb5da6f0cdbe59be47549ee31d46b) ·
[Revised kernel `a1d77f9`](https://github.com/mingley/pure-protobuf/commit/a1d77f9048d9c243cdc1148f8776539859ee1232) ·
[All widths](widths/timing.jsonl) · [Other parse controls](timing.jsonl)

| Packed int64s | Earlier Rust ns | Revised Rust ns | C upb 35.1 ns | Earlier / revised | C / revised |
| --- | ---: | ---: | ---: | ---: | ---: |
| 16 one-byte values | 182.30 | 146.14 | 80.85 | 1.25× | 0.55× |
| 64 one-byte values | 259.48 | 201.42 | 198.67 | 1.31× | 1.00× |
| 256 one-byte values | 500.82 | 474.48 | 682.75 | 1.07× | 1.42× |
| −1 then ten ones | 182.04 | 161.48 | 75.10 | 1.13× | 0.47× |
| 256 values with −1 in the middle | 504.00 | 507.56 | 689.10 | 1.00× | 1.35× |
| 120 mixed one- and two-byte values | 347.02 | 341.02 | 418.00 | 1.02× | 1.21× |

Each row uses the median of 24 blocks in the width comparison. Ratios
are medians of within-block CPU ratios. Values above 1 favor revised
Rust. At 64 values the unrounded C ratio was 0.9951. Revised Rust used
less CPU than C in 9/24 pairs at 64 values and 23/24 at 256. Neither
result qualifies for the 2× target.

## Why reserve capacity

The original vector grew through 4, 8, 16 and larger capacities.
Nine consecutive bytes with their high bits clear prove that at
least nine varints end in the payload. The decoder first checks the
last nine bytes. If they qualify, it decodes the first integer and
checks that each remaining byte represents one whole value. This
covers a leading negative integer. Only then can it reserve once for
the entire run, rounding up as the existing fixed-width path does.
The same typed loop still handles every value and any malformed data.

With 256 small values, allocation requests fell from 13 to 7 and
requested bytes from 8,610 to 4,578. For −1 followed by ten ones,
requests fell from 9 to 7, bytes from 930 to 738 and instructions
from 3,055 to 2,628. See the [original](base.svg) and [revised](fast.svg)
profiles. With −1 in the middle of 256 values both kernels still
requested 8,610 bytes. A broader bulk conversion trial slowed the
120-value mixed case. Keep that case and the wide-value positions
when testing another decoder.

The [earlier](base.jsonl) and [revised](fast.jsonl) kernels agreed on
72 canonical inputs. The [width profiles before](widths/base.jsonl)
and [after](widths/fast.jsonl) check 24 combinations. The biggest
instruction increase was 0.56% or less. No heap count grew. Revisit
if controls add over 1% instructions, the target gain falls below
2%, memory grows or timing losses repeat.

## Correctness and limits

The [Rust reader](../read.rs) calls `Batch::parse` on unmodified
`protoc --rust_out` bindings. The [C reader](../read.c) uses the
same MiniDescriptor. Both check required fields and release a fresh
arena per operation. The [189 split checks](split.txt) cover fixed
fields and booleans. The [field 7 checks](edge.py) add [88 canonical,
71 normalized and 13 malformed inputs](edge.json). C verifies
canonical output. Rust also checks normalization and rejects invalid
input. The [merge tests](../../../../tests/upb_kernel/decode.rs) check
the retained prefix after errors.

The [native conformance suite](native.json) passed through Edition
2023. The [Google-generated path](rust-out.json) remains incomplete.
The two required binary/JSON passes each succeeded on 2,834 tests
and skipped 2,796. Text skipped all 909. The recommended run still
accepted invalid UTF-8 in an unregistered string extension. The
[registration controls](../../kernel-google-conformance-20261207/README.md)
explain this failure. The shared suites passed 248 tests with seven
documented exclusions.

## Reproduce

Run from the repository root on Linux. This shared x86-64 AMD EPYC
9V74 host used Rust 1.100.0 release builds, protoc 35.1, GCC -O3
with NDEBUG and Valgrind 3.24.0. The [replay](replay.sh) checks
the pinned upb and UTF-8 source hashes. With a populated offline
Cargo cache, set `UPB_INCLUDE` to the `libupb` source directory from
`protobuf-4.35.1-release`. Reserve one logical CPU for timings.

```sh
d=docs/evidence/kernel-packed-decode/short-tail
python3 -B "$d/check.py"
python3 -B docs/benchmarks/targets.py --kernel
work=$(mktemp -d)
CPU=2 bash "$d/replay.sh" "$work/run"
cargo test --locked -p pbrs --lib --test upb_kernel --test fuzz_parse
bash scripts/test-rust-out-shared.sh
bash scripts/conformance.sh
bash scripts/conformance.sh --testee rust-out
```

Use `bash "$d/replay.sh" "$work/check" --check` to omit timings.
The last conformance command returns a failure until the Google
path qualifies. Each timing campaign balances all 24 orders of
two original processes, revised Rust and C. Logs contain CPU ns
for 256 batches and p50 and p99 batch wall ns, with batch size `n`.
The throttle count held at 13,256 across the [width run](widths/pre)
[finish](widths/post) and the [full run](pre) [finish](post).
Independent hosts remain outstanding.
