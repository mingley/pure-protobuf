# Does cloning 1,024 empty byte strings still slow down?

**The earlier 0.82× result did not repeat.** On two fresh builds each run
on two CPUs, the older runtime divided by the newer one ranged from 0.981×
to 1.019× across both names of this input. Each number is the median of
24 paired process CPU ratios. The cause of the [original build-two loss](analysis/README.md)
remains open. These measurements give us no reason to change the static
empty check.

[All pairs by build and CPU](table.md) · [Raw times](cross.jsonl) · [Branch profiles](branches.jsonl) · [Main benchmarks](../../benchmarks/README.md#google-wire-kernel)

## Where C still leads

The [generated Rust driver](../kernel-byte-payloads/copy.rs) clones and
drops a parsed message. The peer does the equivalent operation in C upb
35.1. Ratios above one favor Rust. Each range covers four paired medians.
The final column counts individual pairs reaching 1.5× against C.

| Byte strings | C / Rust | ≥1.5× |
| --- | ---: | ---: |
| One empty | 0.371–0.384× | 0/96 |
| 16 empty | 1.353–1.383× | 8/96 |
| 1,024 empty | 7.886–8.208× | 96/96 |
| Identical empty input, scheduled separately | 8.133–8.350× | 96/96 |
| 1,024 from a 26-value cycle | 1.987–2.026× | 93/96 |
| 1,024 draws from 32 labels | 1.587–1.651× | 86/96 |
| 1,024 distinct except every eighth empty | 0.249–0.253× | 0/96 |
| 1,024 distinct | 0.223–0.227× | 0/96 |

The two empty names use the same wire and binaries. Counting both as
independent workloads would exaggerate coverage. The 32-label change
still beat earlier Rust by 8.32–8.64×. With distinct values, the copy
needed 1,032 allocation requests and took about 30 µs versus 6.6 µs in C.
This is a better place to look for savings.

## What changed between builds?

[3e860a7](https://github.com/mingley/pure-protobuf/tree/3e860a7296937750d72f52c1d247d3cf78fe3ed6)
and [1f71a0b](https://github.com/mingley/pure-protobuf/tree/1f71a0b0bd1b78bce88a3d95440d356f4773f53a)
both check each slot for the same static empty header before considering
the label dictionary. We recorded the loop disassembly on x86-64 and ran
Callgrind with branch simulation separately from the process CPU tests.
Both builds gave the same results within each revision on both empty inputs.

| Eight copies and drops | Earlier Rust | Updated Rust |
| --- | ---: | ---: |
| Static check address | `0x2ea60` | `0x2ae80` |
| Allocation requests and frees | 48 each | 48 each |
| Requested bytes | 133,720 | 133,720 |
| Simulated instructions | 200,600 | 200,600 |
| Conditional branches / misses | 157,320 / 118 | 157,320 / 122 |
| Indirect branches / misses | 304 / 17 | 304 / 1 |

Each loop starts on a 32-byte boundary and uses seven instructions,
including three conditional branches. These are simulated totals for
the entire operation. The original binaries were not available for
hardware counters. We cannot infer the original code placement from
these rebuilds.

[Counting matches](count/trial.patch) after the first block and
[checking blocks of eight](fold/trial.patch) both lost in a separate
single-build screen on [a332b64](https://github.com/mingley/pure-protobuf/tree/a332b64237f135a716f9e9af3102ce1a24ef0b25).
For the 1,024-empty case, earlier Rust / trial was
[0.888×](count/timing.jsonl) and [0.739×](fold/timing.jsonl).
The identical repeat / trial was 0.870× and 0.764×. The screens ran
concurrently on CPUs 1 and 2. Both trials stopped there.

## Replay

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-empty-clone-control
python3 -B "$d/check.py"
python3 -B "$d/cross.py" "$d/cross.jsonl" | diff -u "$d/table.md" -
python3 -B "$d/cross.py" --pilot "$d/pilot.jsonl" | diff -u "$d/pilot.md" -
python3 -B "$d/analysis/history.py" | diff -u "$d/analysis/table.md" -
```

Use the [same toolchain and direct C library](../kernel-dictionary-clones/README.md#rebuild-the-comparison)
to rebuild. Linux affinity, cgroup v2, GNU objdump and Callgrind 3.24.0
were available. The [first](build-1.sha256) and [second](build-2.sha256)
builds had different Rust binary hashes and the same C hash.

```bash
set -euo pipefail
d=docs/evidence/kernel-empty-clone-control
tmp=$(mktemp -d)
for n in 1 2; do
    taskset -c "$n" bash docs/evidence/kernel-dictionary-clones/replay.sh "$tmp/build-$n" clone
done
python3 -B "$d/cross.py" --capture "$tmp" > "$tmp/raw.jsonl"
python3 -B "$d/cross.py" "$tmp/raw.jsonl"
python3 -B "$d/branch.py" "$tmp" > "$tmp/branches.jsonl"
bash "$d/trials.sh" "$tmp/trials"
```

We used all 24 launch orders of earlier Rust, its identical repeat,
updated Rust and C. Each order crossed both fresh builds with CPUs 1
and 2 in randomized sequence. Each launch ran 16 warmup batches and
256 measured batches. The raw triples are total process CPU nanoseconds
and batch p50 and p99 wall nanoseconds. CPU per copy divides the total
by `256 × n`. The [four-case pilot](pilot.md) used the same batch
sizes, including four copies per batch for 1,024 empties.

This was one shared AMD EPYC host with other builds running. Cgroup
throttling counters did not change during either crossover. Keep this
diagnostic separate from the full matrix. Independent hosts, matched
allocator checks and a direct comparison with the original slower
binary would be needed for a general explanation.
