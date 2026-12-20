# What does allocation alone cost during two generations of cloning?

On 1,024 distinct eight-byte values, a single edit gave Rust and upb
almost the same number of allocation calls. With half the elements
edited the [previous experiment](../prefilter.md) removed 2,067 calls,
but still needed 1,552 against upb's 20. Replaying those requests on
glibc took 29.53 µs against 0.53 µs. This explains why reducing the number
of independent owners is worth testing even when one clone is fast.

| Allocator | Edits | Base calls | Compact calls | C calls | Base µs | Repeat µs | Compact µs | C µs |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| glibc | First | 21 | 21 | 20 | 0.195 | 0.196 | 0.194 | 0.505 |
| glibc | Half | 3,619 | 1,552 | 20 | 84.22 | 84.91 | 29.53 | 0.53 |
| glibc | All | 3,089 | 3,089 | 20 | 61.73 | 63.78 | 64.10 | 0.51 |
| jemalloc | First | 21 | 21 | 20 | 0.196 | 0.191 | 0.211 | 0.264 |
| jemalloc | Half | 3,619 | 1,552 | 20 | 45.99 | 47.99 | 18.72 | 0.26 |
| jemalloc | All | 3,089 | 3,089 | 20 | 38.05 | 36.10 | 37.38 | 0.27 |

[Every fixture and loop control](cases.md) · [Events](events.jsonl.gz) · [Samples](alloc.csv.gz)

## Interpretation

These are CPU times for a synthetic allocator replay. The full operation
also parses, touches pages, copies payloads, manages arenas and serializes.
The replay omits all of that work, except for copies within `realloc`.
The event loop itself costs time. Its control uses the same handles
without allocator calls. Neither timing is subtracted from another.
Compare the independent [end-to-end measurements](../prefilter/tables.md)
before drawing conclusions about application latency.

[Capture](capture.py) checks each of 153 histories on both allocators
against all eight [archived heap snapshots](../prefilter/heap.csv.gz).
It also reconstructs requested totals, live and peak bytes, and verifies
that the handle histories match across allocators. Each JSON line has
fixture, edit mode, implementation and stages. A pair is a handle and size
in bytes. Positive sizes allocate or resize a live handle, zero frees it.
The extra final stage releases the 288-byte thread cache left by Rust.
This models a complete lifetime including teardown. Actual workers may
reuse the cache.

[Replay](replay.c) uses `malloc` for ordinary Rust allocations, `realloc`
for resizes and all upb requests, and `free` for both. The capture checks
Rust's size and natural alignment requirements on x86-64 Linux. Each
of eight blocks shuffles all fixture and allocator pairs. Four balanced
orders rotate the implementations, then repeat with the order of the
control and real loops reversed. Repeat runs the identical base history
in a separate process. Each process warms both loops eight times and
then runs 8 to 16,384 complete histories per loop. The CSV keeps all
3,264 batch totals. Results from one shared host have scheduling and
allocator noise, especially with short histories.

Two design checks follow from the literature. [Berger, Zorn and
McKinley, Table 4](https://people.cs.umass.edu/~emery/pubs/berger-oopsla2002.pdf)
found that retaining objects in regions increased peak memory by 6–63%
in their workloads. Check bytes still live after dropping each generation
as well as call counts. [Mimalloc](https://www.microsoft.com/en-us/research/uploads/prod/2019/06/mimalloc-tr-v1.pdf)
uses separate lists for remote frees. A single thread cannot test the
cost of moving owners between workers. Cross-thread disposal remains open.

## Replay on x86-64 Linux

Use [the same pinned inputs](../README.md), Rust 1.100, protoc 35.1,
GCC 14.2, Python 3.11 or later, glibc 2.41 and Debian libjemalloc2.
The run on December 20, 2026 used one AMD EPYC 9V74 logical CPU.
For the first command use an unused output directory. The capture
requires matching usable sizes. With other allocators, use the saved
events for the timing step and report the different configuration.

```sh
dir=docs/evidence/kernel-short-owners/allocator
out=/tmp/owner-alloc
export PBRS_BENCH_LOCK=/tmp/pbrs-bench.lock
bash "$dir/capture.sh" "$out" "$PWD/third_party/protobuf"
gcc -std=c11 -O3 -Wall -Wextra -Werror -fno-builtin -o "$out/replay" "$dir/replay.c"
flock "$PBRS_BENCH_LOCK" taskset -c 3 python3 -B "$dir/measure.py" "$out"
gzip -n -9c "$out/alloc.csv" > "$out/alloc.csv.gz"
python3 -B "$dir/report.py" "$out" > "$out/cases.md"
python3 -B "$dir/report.py" "$dir" | diff -u "$dir/cases.md" -
```
