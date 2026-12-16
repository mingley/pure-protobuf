# Repeated bytes and string storage in the Google-generated kernel

**Hold both experiments.** Pairing byte-vector headers sped up a fresh
parse of 256 eight-byte values by 1.54–1.56× over the prior Rust kernel.
C upb still used about one third of that CPU. Joining many small messages
retained more memory, and two packed-number controls were slower.

[Stock `5dda141`](https://github.com/mingley/pure-protobuf/commit/5dda141618931513edd161b4017a2841d847e750) · [Single header](single.patch) · [Paired headers](pair.patch) · [Public Rust caller](../kernel-packed-decode/read.rs) · [C upb caller](../kernel-packed-decode/read.c)

## Fresh parse and drop

Each arm checks required fields, exposes the parsed message to an
optimization barrier and releases it. Times are median process CPU ns
per call for the [full run](bytes/timing.jsonl). Ratios are medians of
within-block CPU ratios for that run and the [repeat](bytes/focus/timing.jsonl).
A ratio above 1 favors the paired candidate. Each run includes all 24
process orders of the stock Rust executable twice, the paired candidate
and direct C upb 35.1.

| Repeated input | Stock Rust | Paired Rust | C upb | Stock / paired | C / paired |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 × 8 B | 151 | 144 | 55 | 1.040× / 1.046× | 0.384× / 0.380× |
| 8 × 8 B | 544 | 470 | 178 | 1.155× / 1.156× | 0.380× / 0.381× |
| 32 × 8 B | 1,817 | 1,594 | 579 | 1.136× / 1.161× | 0.364× / 0.357× |
| 256 × 8 B | 18,815 | 12,027 | 3,979 | 1.557× / 1.538× | 0.330× / 0.325× |
| 1,024 × 8 B | 73,707 | 48,642 | 15,185 | 1.513× / 1.519× | 0.313× / 0.314× |
| 8 × 12 B strings | 590 | 503 | 227 | 1.166× / 1.178× | 0.453× / 0.451× |

The paired candidate used less median CPU on all 21 repeated inputs and
all 10 repeated comparisons. No repeated byte workload reached the 2×
target against C upb. Timing excludes field access and clone. See the
[flat schema](packed.proto), [inputs](fixtures.py) and Callgrind profiles
for 256 values [before](base.svg) and [after](pair.svg).

## Why the layout matters

Parsed and cloned repeated values refer to stable `Vec<u8>` headers.
The current arena stores their boxes in a growing vector. The first
experiment reused the [message ownership chain](../kernel-upb-lifecycle-20261207/first-message/README.md)
for byte headers. Each added link increased the allocation size from
24 to 32 bytes. At 1,024 eight-byte values, live requested bytes dropped
by eight but glibc usable bytes rose from 74,304 to 82,328.

The second experiment shared a link between two headers. A node keeps
its first header fixed and initializes its second slot at most once.
At the same length, allocation requests fell from 2,072 to 1,551 and
live usable bytes fell to 70,040. These are allocator observations on
one host. They do not measure RSS.

[Stock allocations](bytes/base.heap) · [Single](bytes/single.heap) · [Paired](bytes/pair.heap) · [Linux meter](heap.rs)

**Fusion changes the result.** The [generated parent](donor/packed.proto)
receives [independently parsed children](donor/main.rs) through
`children_mut().push(...)`. With one value per child, a half-full node
stays attached to every transferred list. With 64 children holding one
eight-byte value each, requests fell from 661 to 592, but live requested
bytes increased from 23,017 to 24,545. Live glibc usable bytes rose from
27,120 to 28,984 (+6.9%). At two values per child, both slots were filled
and the same measures fell. A future design should avoid reserving a
second header for every singleton donor.

Each heap row records requests, cumulative requested bytes, live
requested and usable bytes, then the same two live counts after clear.
The flat rows show parse then clone. The [stock](donor/base.heap) and
[paired](donor/pair.heap) parent rows start with the child input and
child count. Every child was read back and reserialized. Clear retained
the arena storage. Both live counters returned to zero on drop.

## Other controls and safety

The [21 packed cases](ordinary/timing.jsonl) retained their wire and
allocation-count behavior. The list starting with −1 followed by ten
ones fell to 0.982× and [0.979× on repeat](ordinary/focus/timing.jsonl).
The 32-float input fell to 0.957× in the full run. Both executed roughly
four fewer instructions. The cause remains unresolved. These controls
and the fusion loss keep the patch out of the current benchmark tables.

The [paired patch](pair.patch) takes its first pointer after the node
enters the arena. An exclusive arena borrow initializes the vacant
`OnceCell` without moving the first header. Fusion writes only the link
and transfers ownership. Each node is reclaimed once in an iterative
drop. Two tests held pointers across growth, chained fusion and donor
reuse, and exercised small-stack destruction. They passed under Miri
nightly-2026-12-06 with strict provenance on both Stacked and Tree
Borrows. The two tests, 50 kernel tests and 109 canonical generated
wire checks passed on Rust 1.85 and 1.100. The glibc-only heap meter runs
natively and reads usable sizes only while System allocations are live.

## Replay

Run from the repository root. The [setup](../kernel-packed-decode/README.md#reproduce)
uses Rust 1.100.0, protoc 35.1, GCC 14.2 and Valgrind 3.24.0. This
dev-loop run used CPU 3 on a shared Linux x86-64 AMD EPYC 9V74 host with
glibc 2.41. No additional cgroup throttles occurred during the four runs.

```sh
d=docs/evidence/kernel-byte-headers
python3 -B "$d/check.py"
python3 -B "$d/bytes_timing.py" "$d/bytes"
python3 -B "$d/bytes_timing.py" --focus "$d/bytes/focus"
bash "$d/replay.sh" --check
```

The [replay](replay.sh) works in a temporary directory. Use `--prepare`
for just the source and fixtures, or omit `--check` to include timings.
For safety checks, apply `patch -p1 < /path/to/pair.patch` in a
disposable copy of the stock revision and run these commands there.

```sh
cargo test --offline --no-default-features -p pbrs --lib runtime::arena::tests
cargo test --offline --no-default-features -p pbrs --test upb_kernel
for flags in '' '-Zmiri-tree-borrows'; do
    MIRIFLAGS="-Zmiri-strict-provenance $flags" cargo +nightly-2026-12-06 miri test \
        --offline --no-default-features -p pbrs --lib runtime::arena::tests
done
```
