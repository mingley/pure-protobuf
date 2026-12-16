# Short byte strings in Google-generated Rust clones

[114 measurements](table.md) · [By build](pairs.md) · [Longer batches](longer.md) · [jemalloc](allocator.md) · [Reproduce](#rebuild-the-comparison)

**A deep copy of 1,024 distinct eight-byte values fell from 30.34 to
27.46 µs.** The new Rust executable used less CPU than both launches of the
previous one in 46 of 48 orders with glibc and 47 of 48 with jemalloc.
**C upb still leads** on every distinct-value pair. On the same inputs
the Rust copy still makes 1,032 allocation requests for 49,683 bytes.

| Clone and drop · 1,024 values | Earlier Rust | New Rust | C upb 35.1 | Earlier / new | C / new | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| All distinct | 30.34 µs | 27.46 µs | 6.55 µs | 1.096× | 0.240× | 0/48 |
| Every eighth empty | 27.21 µs | 24.70 µs | 6.73 µs | 1.095× | 0.273× | 0/48 |
| 512 adjacent pairs | 19.25 µs | 19.15 µs | 6.67 µs | 1.007× | 0.351× | 0/48 |
| Draws from 32 labels | 4.15 µs | 4.14 µs | 6.58 µs | 1.001× | 1.576× | 39/48 |
| All distinct · jemalloc | 18.93 µs | 15.59 µs | 6.78 µs | 1.202× | 0.440× | 0/48 |
| Every eighth empty · jemalloc | 16.65 µs | 13.52 µs | 6.77 µs | 1.213× | 0.502× | 0/48 |

Times are medians of process CPU per operation. Ratios are medians of
within-order ratios. The first four rows use glibc. This is one shared
Linux x86-64 AMD EPYC 9V74 host. Independent-host confirmation is open.

## Why some cases changed

[Four trials](../kernel-empty-clone-control/widths/README.md) separated
validation from copying. Specializing just 4, 8 and 16 bytes penalized
some neighboring lengths. [The selected change](../../../src/runtime/layout.rs)
checks complete blocks of eight and then the tail. It rejects mixed tags,
null headers and entirely empty blocks before allocating. For independent
payloads of 1–16 bytes the compiler now sees a constant copy length.
Longer payloads use the original clone. Each destination owns its buffer.

[Simulated instructions](widths.md) fell on all 20 checks, including
447,775 to 428,582 per distinct eight-byte clone. Heap traffic matched.
The [old](first/clone/base.stack) and [new](first/clone/fast.stack)
x86-64 prologues both reserve 56 bytes in `clone_byte_run`. The new
one saves six registers instead of four, adding 16 bytes in that frame.
We did not measure peak stack usage.

## What still misses

Including longer and allocator controls, **4/57 parse and 6/57 clone**
cases reached at least 1.5× C in every pair. On the same C samples,
the two runs of the earlier executable reached 6 and 4 parse cases,
and 10 and 8 clone cases. [All changes in qualification](pairs.md#which-cases-changed-qualification)
are shown even when the median barely moved. In particular the 26-value
cycle cleared 69/72 clone pairs, down from 72/72 on both controls.
The [longer batch](longer.md) for 32-label clones measured 0.980×
previous Rust and 0.990× its repeat. The [earlier empty-clone loss](../kernel-empty-clone-control/README.md)
did not repeat consistently. Parsing code was unchanged.

## Measurement

On December 16, 2026 we compared
[a332b64](https://github.com/mingley/pure-protobuf/commit/a332b64237f135a716f9e9af3102ce1a24ef0b25)
and [fed8b67](https://github.com/mingley/pure-protobuf/commit/fed8b677621fb474757a6a550a112f403c574336)
with direct C upb 35.1. The [Rust](../kernel-byte-payloads/copy.rs) and
[C](../kernel-byte-payloads/copy.c) clone drivers start from a parsed
message. Each copy is dropped in the measured interval. Both drivers
verify serialization separately. Parse includes construction and drop.

Each [first](first/clone/pins.sha256) and [repeat](repeat/clone/pins.sha256)
build used all 24 launch orders of earlier Rust, its identical repeat,
new Rust and C. We pinned the two builds to CPUs 2 and 1 respectively.
An interrupted numeric parse window was discarded after 242 of 504 rows
and restarted in full. Every retained window passed the schedule and
cgroup throttle checks. The [raw rows](first/clone/extras/timing.jsonl)
record total CPU ns and batch wall p50 and p99 ns after 16 warmup
batches. Divide CPU by `256 × n`. Each batch has `n` operations.
[Longer controls](../kernel-byte-payloads/table.py) use four times the
batch size on the second build. jemalloc 5.3.0 applies to all four arms.

## Compatibility

[Ownership checks](check.py) matched the preceding implementation on
[669 inputs](spread.md) through two generations and [94 offsets](reclone.txt).
The two builds also matched on 835 sparse cases per operation. The donor
and fusion checks covered 189 splits, 35 fused runs and 160 copy cases.
Strict-provenance Miri passed 21 focused tests, the generated independent
clone test and the [clone and fusion probe](../kernel-byte-payloads/empty.rs).

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases through Edition 2023. [Google-generated Rust](rust-out.json)
matched its prior results. Required binary/JSON had 2,834 passes and
2,796 skips. All 909 text cases were skipped. Recommended enforcement
still failed `Recommended.Editions.ProtobufInput.RejectInvalidUtf8.String.Extension`.
The shared Rust suites passed 248 integration and 11 unit tests with
seven documented exclusions. See the [compatibility commands](../kernel-dictionary-clones/README.md#compatibility)
using `fed8b67` and the new build directory below.

## Replay the saved results

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-short-payloads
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
p=docs/evidence/kernel-short-payloads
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
for rev in a332b64 fed8b67; do
    bash docs/evidence/kernel-payload-lifetime/reclone.sh "$out/$rev" "$rev" > "$out/$rev.txt"
done
python3 -B "$dict/check.py" --capture "$out/a332b64" "$out/fed8b67" > "$out/copies.jsonl"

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
