# Google-generated fixed-width writes

This shared-host dev-loop screen uses `c1637bccf34338f8907bb07937c2f8c1c10655c4` with only `src/runtime/encode.rs` from `054038557d79ff9e603b42d9892bad0fef7a1b68` substituted. It leaves the sizing code and slot layout unchanged. The fixed-width loop is separate from scalar and variable-width writes. The first slot selects the common conversion. Each value is checked independently so edits to decoded signed fields keep the same wire bits. A large first field gets enough room for both header and payload.

## Repeated writes

Wall p50 and p99 are median ns across 32 alternating pairs, with a fresh output each call. The final column uses separate CPU measurements without per-call clocks. Each C comparison has 12 pairs. Values over one favor Rust. Brackets show paired bootstrap 95% intervals.

| Input | Instructions before → after | p50 before → after | p99 before → after | C upb CPU / candidate CPU |
| --- | ---: | ---: | ---: | ---: |
| 256 fixed32 | 5,879 → 2,814 | 330 → 160 | 346 → 181 | 1.007 [0.949–1.023] |
| 256 fixed64 | 7,500 → 3,202 | 431 → 210 | 476 → 231 | 0.824 [0.818–0.851] |
| 256 bool | 2,686 → 2,205 | 210 → 180.5 | 240.5 → 211 | 1.398 [1.389–1.436] |
| Mixed, 256 each | 42,068 → 21,866 | 2,178.5 → 1,202 | 3,735 → 1,667.5 | 0.687 [0.674–0.721] |

Rust and C upb were close on fixed32. Rust led on bool and C upb led on fixed64 and mixed. All four missed the 2× target. These are already-parsed messages on one CPU. Construction, first encoding, retained storage and end-to-end RPC throughput remain separate questions.

[32-pair samples](results.jsonl) · [Before flame graph](base.svg) · [After flame graph](final.svg) · [Prior peer pairs](base-peer.jsonl) · [Changed peer pairs](final-peer.jsonl)

## Controls

- The [before](base.jsonl) and [after](final.jsonl) runs checked 72 generated cases for byte equality, size and heap traffic. Across one write per case allocation requests fell from 184 to 131, requested bytes from 287,490 to 287,066. Size needed no allocations. An [extra 139 messages](extra.py) exercised an initial packed field around buffer growth boundaries followed by more fields. [Four writes per case](extra.txt) used fewer requests in 110 cases and the same in 29.
- [Public edit controls](edit.rs) append negative values and noncanonical NaN bit patterns, replace decoded slots, index, clone and drop the original. Both Rust versions agree on their output. C upb re-encodes the same bytes.
- Size instructions were unchanged on all 21 profiled inputs. [Dense](dense.jsonl) and [sparse](controls.jsonl) controls run all six permutations of the baseline binary twice and the candidate once. Each process measures 512 blocks of 4,096 calls. Median block p50 divided by 4,096 on mixed-1 was 61.18 / 62.00 / 60.17 ns. On mixed-256 it was 62.25 / 63.56 / 62.22 ns.
- The [earlier inline writer](df47328-tiny.jsonl) lost on empty and single-value writes. One fixed32 took 53.6 / 53.8 / 69.8 CPU ns. That run encountered throttling. With a separate fixed-width helper, [a fresh A/A/B run](tiny.jsonl) measured 54.3 / 53.9 / 48.6 ns. Empty took 29.4 / 28.5 / 30.0 ns. Tiny differences need caution. The long integer pair took 90.6 / 90.7 / 95.7 ns despite similar median wall time. This did not repeat in the [independent 12-pair check](small.jsonl), which measured 94.3 → 92.6 ns for that pair, 28.2 → 28.7 ns for empty and 56.5 → 58.5 ns for scalar. Empty and scalar p50 and p99 were unchanged.
- Substituting the updated decoder from `96a1c6a2a44a013545f5693fcf50dea7bf4a618d` as well reproduced the [same 144 records](combined.jsonl), including allocation counts on all cases and instruction counts on 42. Timings isolate only the writer. A fresh replay changed both arms by 16 instructions on the mixed write and 0.25 on the bytes-only write. The deltas and heap counts repeated exactly.

## Replay

Follow [kernel setup](../kernel-packed/README.md#replay) for the C upb 4.35.1 archive, protoc 35.1, Valgrind and offline Rust dependencies. This Linux x86-64 screen used Rust 1.100.0 on logical CPU 0 of an AMD EPYC 9V74. CPU throttle counters stayed unchanged during the reported peer, size and paired timing runs. The earlier inline version can be replayed with `ENCODER_REV=df47328dafc280740a24eb75c03bf00193c4efbb`.

```sh
d=docs/evidence/kernel-packed-writes
CPU=0 bash "$d/replay.sh" --verify
CPU=0 bash "$d/replay.sh"
python3 -B docs/evidence/kernel-packed/upb-write/peer.py --report "$d/final-peer.jsonl"
python3 -B "$d/tiny.py" --report "$d/tiny.jsonl"
```
