# Why the presence check change is on hold

**Keep the current required-field walk.** A [candidate](candidate.patch)
cut instructions on all 21 inputs. It also made a packed int64 list
consistently slower. The slowdown persisted with six times as many calls per
batch. These local measurements stay outside the current benchmark table.

[Base `5114f45`](https://github.com/mingley/pure-protobuf/commit/5114f45e34e3da019bd1f9854f70205154fe3b8c) · [Prior study](../by-value/README.md) · [Probe](../read.rs)

## What the experiment changed

The candidate tests for required fields and possible children before
looking up presence. The required-field walk still checks absent required
values and follows present messages, groups, repeated children and maps.
No storage layout changed. The fixed64 profiles [before](base.svg)
and [after](fast.svg) show the validation cost dropping from 183 to 141
instructions. The decoder still expands fixed64 values into 16-byte slots.

| Input | Instructions before → after | CPU ratio, full | Repeat | Longer batches | C upb / candidate, full |
| --- | ---: | ---: | ---: | ---: | ---: |
| Empty | 1,160 → 1,120 | 1.035× | 1.041× | 1.007× | 0.538× |
| Scalar | 1,330.5 → 1,288.5 | 1.007× | — | — | 0.599× |
| One fixed32 | 2,083 → 2,041 | 1.012× | — | — | 0.435× |
| 256 fixed64 | 3,677 → 3,635 | 0.998× | 1.013× | — | 0.436× |
| Mixed | 20,727 → 20,667 | 1.012× | 0.984× | 1.004× | 0.673× |
| −1 followed by ten ones | 3,291 → 3,249 | **0.970×** | **0.978×** | **0.984×** | 0.469× |

Each ratio is the median of paired process CPU times. The middle
columns compare prior Rust to candidate Rust. Above 1 favors the
candidate. All 24 process orders include the same baseline binary
twice and C upb 35.1. The [21 cases](quiet/timing.jsonl) and
[eight repeated cases](quiet/focus/timing.jsonl) use the same
[generated Batch bindings](../../kernel-packed/packed.proto)
and [inputs](../../kernel-packed/cases.py) as the previous study.

## Why hold it

With [longer batches](long/timing.jsonl), the two baselines agreed
within 0.3% on the negative-first list. The candidate used more CPU
in 17/24 pairs. Median wall p50 per batch divided by count went from
183.78 to 187.22 ns. The mixed input's CPU ratio fell 1.6% below parity on the repeat
while two runs of the same binary varied by 3.1%. That loss did not
repeat with longer batches. No run saw additional cgroup throttling.
The fixed64 workload remains well below the 2× target against C upb.

The [baseline](base.jsonl) and [candidate](fast.jsonl) matched C
byte for byte on 72 canonical inputs. Both Rust arms had identical
allocation counts, requested bytes and frees, including on [189 split
inputs](split.txt). Six more [generated proto2 cases](control.proto)
cover required and optional fields, absent and repeated children,
out-of-order input and explicit zero values. Their [instruction
changes](controls.jsonl) ranged from −0.82% to +0.09%.
[Kernel tests](../../../../tests/upb_kernel/decode.rs) cover groups,
maps and retained children after merging fragments or replacing oneof cases.

## Reproduce

From the repository root use the [same setup](../README.md#reproduce).
This dev-loop comparison used Linux x86-64 on AMD EPYC 9V74, CPU 0 for
timing, Rust 1.100.0, GCC 14.2, protoc 35.1 and Valgrind 3.24.0.
The generated wire checks and all 50 kernel tests also passed on Rust 1.85.
The replay patches a private copy of `src/runtime/decode.rs`, builds
the [additional consumer](control.rs) and records instructions across
eight fresh parse and drop calls. Remove `--check` to collect timings.

```sh
d=docs/evidence/kernel-packed-decode/presence
python3 -B "$d/check.py"
python3 -B "$d/../timing.py" "$d/quiet"
python3 -B "$d/../timing.py" --focus "$d/quiet/focus"
python3 -B "$d/long.py"
bash "$d/replay.sh" --check
```
