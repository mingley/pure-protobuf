# Exact-width byte copies in generated Rust

**UK-07af, exploratory patches only.** See the [two-build comparison](../../kernel-short-payloads/README.md)
for final results. The 1–16 byte trial helped more widths than the 4/8/16
trial in this screen, but the glibc pairs and string controls need
attention. No distinct 1,024-value timing met 1.5× C upb.

Each patch applies independently to
[`a332b64`](https://github.com/mingley/pure-protobuf/commit/a332b64237f135a716f9e9af3102ce1a24ef0b25).
The [Rust driver](../../kernel-byte-payloads/copy.rs) clones an already
parsed message and drops the fresh copy. [C upb 35.1](../../kernel-byte-payloads/copy.c)
deep-clones into a new arena and frees it. Both check a wire round trip
before measurement. The patches keep the owned `Vec<u8>` per distinct
nonempty payload. All five versions made 1,032 requests for 49,683 bytes
on [unique1024](../../kernel-byte-payloads/controls.py).

## Simulated instructions per clone and drop

| Source | Distinct 8 B | Every eighth empty | Pairs | Width profiles |
| --- | ---: | ---: | ---: | --- |
| [Base](base.jsonl) | [447,775](base.svg) | 397,333 | 302,756 | — |
| [Copy 4/8/16](unique/edit.patch) | [428,317](unique/unique1024.svg) | 380,819 | 302,756 | [unique](unique/widths.md) |
| [Validate exact blocks and remainder](blocks/edit.patch) | [444,968](blocks/unique1024.svg) | 394,526 | 299,949 | [blocks](blocks/widths.md) |
| [Both changes](group/edit.patch) | [425,510](group/unique1024.svg) | 378,012 | 299,949 | [group](group/widths.md) |
| [Block validation and copies 1–16](many/edit.patch) | [428,582](many/unique1024.svg) | 380,316 | 299,949 | [many](many/widths.md) |

Callgrind totals cover eight operations. The copy-only trial added
0.23% at widths 1, 2, 7, 9, 12 and 31. Only the two combined patches
went to timing. Both left the instruction counts for draw32, same1024,
long32 and labels16 unchanged. Each directory contains the source
patch, [example binary pins](many/pins.sha256), seven instruction
counts in `fast.jsonl` and a compressed distinct-value trace.
Identical [base](base.jsonl), [core](core.jsonl) and heap records
([37 core](core.heap), [13 additional](extras.heap)) appear once.

## CPU per clone and drop, 1,024 distinct eight-byte values

| Patch and full table | Base µs | Repeat µs | Trial µs | C µs | Base / trial | C / trial | Beat both Rust runs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [4/8/16 glibc](group/glibc/table.md) | 29.41 | 29.69 | 27.21 | 6.56 | 1.082× | 0.244× | 22/24 |
| [4/8/16 jemalloc](group/jemalloc/table.md) | 18.34 | 18.46 | 15.25 | 6.63 | 1.199× | 0.439× | 23/24 |
| [1–16 glibc](many/glibc/table.md) | 29.61 | 29.77 | 27.02 | 6.63 | 1.090× | 0.244× | 20/24 |
| [1–16 jemalloc](many/jemalloc/table.md) | 17.94 | 18.03 | 14.85 | 6.55 | 1.197× | 0.441× | 24/24 |

On jemalloc, nine-byte copies reached 0.947× base with 4/8/16 and
1.197× with 1–16. On glibc the latter beat both baseline runs in only
3/24 pairs1024 and 4/24 labels16 orders. The two trials ran separately.
Each used one build and a repeat of the same baseline binary. Other
cores ran compilation. Cgroup throttle counters stayed fixed within
each capture. These observations cannot qualify a runtime change.

[Raw capture](width.py) used all [24 process orders](../../kernel-packed-decode/timing.py)
per input on CPU 0. Each arm records total CPU ns for 256 operations
then wall p50 and p99 ns. Tables use separate medians for times and
paired ratios. Each allocator directory includes `timing.jsonl.gz`
and `throttle.txt`. The enlarged C check buffer was used only for
[untimed width checks](../../kernel-payload-lifetime/widths.sh).

## Replay

From the repository root with the base commit available, replay the
saved source patches, distinct profiles, width checks and timed tables.

```bash
p=docs/evidence/kernel-empty-clone-control/widths
bash "$p/replay.sh"
```

For fresh runs, follow the [Linux toolchain and C upb setup](../../kernel-payload-lifetime/README.md#rebuild-the-comparison)
with CPUs 0, 1 and 3 available. The [wrapper](probe.sh) adapts the
[locked build](../../kernel-byte-payloads/build.sh). The original
scratch root was `/dev/shm/pbrs-28`. Paths can change binary hashes.
Compare the new pins and [input hashes](data.sha256) before timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
export stage=$(mktemp -d)
unset LD_PRELOAD
for mode in unique group many blocks; do
    case $mode in
        unique|group) cpu=3 ;;
        many) cpu=0 ;;
        blocks) cpu=1 ;;
    esac
    taskset -c "$cpu" bash "$p/probe.sh" "$mode"
    diff -u "$p/$mode/pins.sha256" "$stage/$mode/pins.sha256" || true
    for allocator in glibc jemalloc; do
        [[ $mode == group || $mode == many ]] || continue
        out=$stage/$mode/$allocator
        mkdir "$out"
        preload=()
        if [[ $allocator == jemalloc ]]; then
            preload=(LD_PRELOAD=/usr/lib/x86_64-linux-gnu/libjemalloc.so.2)
        fi
        taskset -c 0 env "${preload[@]}" python3 -B "$p/width.py" --capture \
            "$stage/$mode/clone/extras" > "$out/timing.jsonl" 2> "$out/throttle.txt"
        python3 -B "$p/width.py" "$out"
    done
done
```
