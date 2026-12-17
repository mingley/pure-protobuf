# Cloning adjacent byte strings in Google-generated Rust

[114 measurements](table.md) · [Every build](pairs.md) · [Longer batches](longer.md) · [jemalloc](allocator.md) · [Reproduce](#rebuild-the-comparison)

**Cloning 512 adjacent pairs of eight-byte values fell from 19.04 to
17.49 µs of process CPU.** The new build beat both runs of the previous
one in 43/48 glibc comparisons and 46/48 jemalloc comparisons. C upb
remains faster in every adjacent-pair comparison.

| Clone and drop · 1,024 values | Earlier Rust | New Rust | C upb 35.1 | Earlier / new | C / new | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 adjacent pairs | 19.04 µs | 17.49 µs | 6.54 µs | 1.085× | 0.374× | 0/48 |
| All distinct | 27.35 µs | 27.41 µs | 6.57 µs | 0.993× | 0.237× | 0/48 |
| Every eighth empty | 24.44 µs | 24.37 µs | 6.86 µs | 1.001× | 0.281× | 0/48 |
| Draws from 32 labels | 4.06 µs | 4.07 µs | 6.52 µs | 0.997× | 1.581× | 43/48 |
| 512 adjacent pairs · jemalloc | 13.13 µs | 10.97 µs | 6.72 µs | 1.202× | 0.607× | 0/48 |
| All distinct · jemalloc | 15.48 µs | 15.63 µs | 6.69 µs | 0.996× | 0.431× | 0/48 |

Times are medians per operation. Ratios are medians of within-order
ratios. The first four rows use glibc. All results are local to a shared
Linux x86-64 AMD EPYC 9V74. Independent hardware is still needed.

## Why adjacent pairs improved

[Allocator profiles](../kernel-distinct-owners/README.md) showed that
pairs still did nearly as much work outside the allocator as C did in
total. The [new clone](../../../src/runtime/layout.rs) now uses the same
length-specialized copies as independent values. For 8–16 byte strings
the [equality check](../../../src/runtime/decode.rs) compares both ends,
covering every byte. Longer strings retain normal slice equality.
Grouping still requires matching lengths and contents.

[Before](base.svg) and [after](fast.svg) profiles show clone and drop.
Simulated instructions fell [5.51–8.15%](widths.md) for groups of
two, three, five and eleven. The mixed case increased 0.10%.
Allocation requests and peak live bytes matched for every width.
For pairs the kernel still makes 520 requests for 33,299 bytes.
The [earlier](first/clone/base.stack) and [updated](first/clone/fast.stack)
x86-64 prologues save six registers in `clone_byte_neighbors` and
reserve 120 and 104 bytes respectively. Peak stack use is unmeasured.

## What still misses

Including [all controls](pairs.md#which-cases-changed-qualification),
5/57 parses and 10/57 clones reached 1.5× C in every pair. Earlier
Rust reached 5 and 3 parses and 9 and 10 clones in its two invocations
against the same C samples. A 16-label draw cleared 118/120 clone pairs
after the change, down from 119/120 and 120/120. The two jemalloc builds
disagreed on distinct values (1.033× and 0.948× earlier / new CPU).
There is no reliable distinct-value win here.

## Measurement

On December 16, 2026 we compared
[11a7f18](https://github.com/mingley/pure-protobuf/commit/11a7f18f97a633990d406f4cf8ec8de36ba7cad2)
and [627a9bd](https://github.com/mingley/pure-protobuf/commit/627a9bdd6588da4a50738ff7f7892e0d30b9efc4)
with Google protobuf 35.1. For each input, two fresh builds on CPUs 2
and 1 ran all 24 orders of earlier Rust, its identical repeat, updated
Rust and direct C. Both drivers verify the wire before the measured
loop. The [Rust](../kernel-byte-payloads/copy.rs) and
[C](../kernel-byte-payloads/copy.c) clone tests copy one live message and
drop the result. Parsing and dropping fresh messages is a separate test.
Each [timing row](first/clone/extras/timing.jsonl) contains total process
CPU ns and batch wall p50 and p99 ns for 256 batches after 16 warmups.
Divide CPU by `256 × n`. Longer controls quadruple `n`. The allocator
control uses jemalloc 5.3.0 on all arms. No retained interval showed
cgroup throttling.

## Compatibility

[Ownership checks](check.py) matched the earlier implementation on
[669 wires](spread.md) through two clone generations and [94 offsets](reclone.txt).
Both builds matched on 835 sparse inputs per operation. The controls
include 189 splits, 35 fused runs and 160 copies. The [unit test](../../../src/runtime/layout.rs)
changes each byte separately, varies lengths 0–17 and checks a fresh
copy after dropping each donor.

[Strict-provenance checks](../kernel-dictionary-clones/README.md#compatibility)
covered 22 focused tests plus shared ownership and the generated clone
and fusion probe on `627a9bd`. Conformance on the combined revision
`d8f0a51` passed [6,540 native cases](native.json) and
[2,834 required Google Rust binary cases](rust-out.json). Google Rust
still skips text and fails the recommended Editions UTF-8 extension case.

## Replay the saved results

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-neighbor-copies
dict=docs/evidence/kernel-dictionary-clones
python3 -B "$p/pairs.py" | diff -u "$p/pairs.md" -
python3 -B docs/evidence/kernel-payload-lifetime/widths.py "$p/widths.jsonl" | diff -u "$p/widths.md" -
python3 -B "$dict/spread.py" "$p/spread.jsonl" | diff -u "$p/spread.md" -
python3 -B "$p/check.py"
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
python3 -B "$dict/memory.py" "$p"
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/evidence/kernel-distinct-payloads/allocator.py "$p" | diff -u "$p/allocator.md" -
```

## Rebuild the comparison

Use Linux x86-64, glibc, cgroup v2, Rust 1.100.0 with the locked crates
cached, protoc 35.1, GCC 14.2, Valgrind 3.24 and CPUs 1 and 2.
Use jemalloc 5.3.0 for the additional control. Set `JEMALLOC` to the
absolute library path if it differs from the Debian x86-64 default.
Set `UPB_INCLUDE` and `UPB_LIBRARY` per the [C upb setup](../kernel-packed/README.md#replay).
The SHA-256 of `liblibupb.a` was
`4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.
The [build wrapper](replay.sh) uses the previous study's drivers and
pins both Rust revisions. Use a checkout containing both commits.
Keep other builds and benchmarks off the host during timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-neighbor-copies
dict=docs/evidence/kernel-dictionary-clones
prev=docs/evidence/kernel-distinct-payloads
out=$(mktemp -d)
for phase in first repeat; do
    mkdir "$out/$phase"
    for op in parse clone; do
        taskset -c 2 bash "$p/replay.sh" "$out/$phase/$op" "$op"
    done
    taskset -c 2 bash "$d/generated.sh" "$out/$phase/parse"
done
python3 -B "$d/verify.py" "$out"
taskset -c 2 bash "$p/replay.sh" "$out" ownership
python3 -B "$d/check_ownership.py" "$out/ownership"
bash "$p/fused.sh" "$out"
python3 -B "$dict/memory.py" "$out" capture
for op in parse clone; do bash "$p/profile.sh" "$out/first/$op"; done
python3 -B "$dict/spread.py" --capture "$out/first/parse/extras" > "$out/spread.jsonl"
python3 -B "$dict/spread.py" "$out/spread.jsonl"
for rev in 11a7f18 627a9bd; do
    bash docs/evidence/kernel-payload-lifetime/reclone.sh "$out/$rev" "$rev" > "$out/$rev.txt"
done
python3 -B "$dict/check.py" --capture "$out/11a7f18" "$out/627a9bd" > "$out/copies.jsonl"

mkdir "$out/width-check"
cp -RL "$out/first/clone/extras" "$out/width-check/"
bash docs/evidence/kernel-payload-lifetime/widths.sh "$out/width-check" > "$out/widths.jsonl"
python3 -B docs/evidence/kernel-payload-lifetime/widths.py "$out/widths.jsonl"

for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
bash "$prev/allocator.sh" "$out"
python3 -B "$prev/allocator.py" "$out"
```
