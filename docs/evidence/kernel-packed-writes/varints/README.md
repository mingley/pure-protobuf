# Writing packed integers in the Google-generated kernel

**December 16, 2026 · UK-07t · local dev-loop**

[`525860a`](https://github.com/mingley/pure-protobuf/commit/525860a3da24bd3d6e6dfd247827aec976c593e3)
sizes packed integers, writes the header and encodes values straight into
the output. This removes a temporary vector and a copy. For 120 int64s,
the writer requested **163 bytes in one allocation**, down from 667 bytes
in seven requests. The extra sizing pass still costs CPU. **Only booleans
met 1.5× C upb in all 24 repeats** of each write in the
[nine-case table](../../../benchmarks/README.md#google-wire-kernel).

## Which writes improved?

Each row compares serialization of the same parsed message to a fresh
output, including release of the output. CPU times are medians in ns.
The ratios are medians of individual pairs. Higher is faster for the
revised Rust writer.

| Message | Previous Rust | Revised Rust | C upb 35.1 | Previous / revised | C / revised | Rust wins vs C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 small, 2 wide int64s | 94.23 | 41.55 | 56.44 | 2.26× | 1.36× | 24/24 |
| 2 wide int64s | 62.86 | 39.74 | 55.38 | 1.59× | 1.40× | 24/24 |
| Negative int64 followed by 10 ones | 77.48 | 55.30 | 60.56 | 1.40× | 1.10× | 24/24 |
| 120 mixed-width int64s | 336.14 | 296.59 | 334.06 | 1.14× | 1.14× | 23/24 |
| Small mixed message | 182.04 | 170.13 | 130.65 | 1.08× | 0.77× | 0/24 |
| Large mixed message | 1,085.47 | 1,012.55 | 845.30 | 1.07× | 0.83× | 0/24 |

[Raw CPU counts](peers.jsonl) · [Per-operation wall samples](timing.jsonl) ·
[Inputs](../../kernel-packed/cases.py) · [Rust](../../kernel-packed/upb-write/write.rs)
· [C](../../kernel-packed/upb-write/peer.c)

The 120 values repeat `1, 2, 128`. The mixed messages include seven
fixed-width or boolean lists, three int64s, a scalar and a bytes field.
C upb still won all 48 mixed pairs. The 9,512-byte output requested
31,907 bytes over six allocations. Each C operation creates and frees
its own output arena. Each Rust operation creates and drops a Vec.
Both verify the entire wire before timing and the total length afterward.
This comparison covers neither a reusable arena nor end-to-end RPCs.

## Controls and decision

The target was to cut temporary allocations without increasing growth
for a later field. Reserving the whole field **before** writing its
header left a 21-byte vector where the old implementation retained
32 bytes. The [regression test](../../../../src/runtime/encode.rs)
covers empty, partially filled and full buffers across int32, int64,
unsigned, ZigZag and enum fields. The revised code keeps the original
first-field reservation, writes the header and then reserves the payload.

[Before](base.jsonl) and [after](final.jsonl) include all 72 inputs for
size and write. Five more scalar inputs have separate [before](scalar/base.jsonl)
and [after](scalar/final.jsonl) captures. Across 154 comparisons, requests,
requested bytes and frees never increased. None of the 52 profiled operations
exceeded the 1% instruction limit. The six writes above reduced instructions
by 4–51%. The 120-ID [original](base.svg) and [revised](final.svg)
Callgrind profiles show 6,080 and 5,836 instructions per write. All
[132 int64 cases](ids.txt) saved requests, with no growth in
[139 additional controls](extra.txt). Revisit the change if wire output
differs, if the target drops below a 2% instruction or allocation reduction,
or if a primary control exceeds the 1% regression budget.

The [time probe](size.txt) gained 5,540 bytes of executable text. A
[separate build](held/shared.patch) against `b4c4ea1` that shared more
header code saved space but slowed the single fixed32 control by
[1.85%](held/long-1.jsonl) and [2.03%](held/long-2.jsonl) in longer checks.
We kept the faster version. Some wall samples for very short calls moved by one clock step.
We checked aggregate CPU on two CPUs of the same shared host. The six
target cases improved in [both](batch-2.jsonl) [series](batch-1.jsonl).
One alternating scalar control cost 1.52% more on [CPU 1](long-1.jsonl)
and 0.29% more on [CPU 2](long-2.jsonl) in longer windows. A suffix size
query moved +1.73% and −1.91% in the [two](size-2.jsonl)
[runs](size-1.jsonl). Keep both controls in follow-ups.
This is a local instruction and allocation win. It does not establish
a universal latency improvement or independent-host qualification.

A [second experiment](held/adjacent.patch) on `525860a` reserved space for
adjacent arrays. It cut the large mixed write from six requests to two but
increased instructions by 2.8%. The smaller mixed case cost 27% more
instructions. Both exceeded the control budget, so neither result changes
the production table. Compare [before](held/base.jsonl) and
[after](held/final.jsonl) by message and operation.

## How stable is the result?

A [clean rebuild](rebuild/peers.jsonl) repeated the writer wins on all six
target cases. For 120 int64s the medians were 349.5 ns before and
299.3 ns after, against 344.2 ns for C upb. The main table keeps the
first run. Both runs were on the same machine.

The **size-only** executable for those 120 values was sensitive to the
build. We interleaved all four executables on [CPU 2](rebuild/cross-2.jsonl)
and [CPU 1](rebuild/cross-1.jsonl) in 24 orders per CPU. On the
[first build](rebuild/first.txt), the revised binary ran 9.8% and 9.7%
faster by CPU time. On the [rebuild](rebuild/clean.txt) it took 5.0% and
5.5% longer. The sizing function moved within the binaries but its code
size stayed constant. Both versions executed 3,196 instructions with
zero allocations per query in both builds. This result warrants a
follow-up on the size loop. We make no speed claim for sizing.

## Correctness

The comparison uses [`b4c4ea1`](https://github.com/mingley/pure-protobuf/commit/b4c4ea10127cd63f580805c17abc98e2726a3b96)
and the production code in `525860a`. A clean rebuild from the two commits
reproduced all request, byte and free counts. Build paths affected binary
hashes and a few absolute instruction counts. Both builds passed the same
instruction gate. The harness checks canonical messages and edited values
against the pinned C runtime.

At `525860a`, 296 library, kernel and parser tests passed.
The shared Rust suite passed 248 tests with seven documented exclusions.
[Native conformance](native.json) passed 5,631 binary and JSON tests and
909 text tests per pass. [Google-generated conformance](rust-out.json)
still has 2,796 binary and JSON skips and 909 text skips. The recommended
UTF-8 extension case still fails. The runner stops at Edition 2023.

## Replay

Read the archived samples from the repository root with Python 3.11 or
newer. The extra size check uses the earlier batch driver on three inputs.

```bash
set -euo pipefail
d=docs/evidence/kernel-packed-writes/varints
python3 -B "$d/check.py"
python3 -B "$d/timing.py"
python3 -B "$d/timing.py" "$d/rebuild"
tmp=$(mktemp -d)
sed 's/^CASES = .*/CASES = ("suffix", "varint", "mixed-256")/' "$d/../sparse/batch.py" > "$tmp/sizes.py"
for cpu in 2 1; do
    python3 -B "$d/batch.py" "$d/batch-$cpu.jsonl"
    python3 -B "$d/batch.py" --long "$d/long-$cpu.jsonl"
    python3 -B "$tmp/sizes.py" "$d/size-$cpu.jsonl"
    python3 -B "$d/rebuild/cross.py" "$d/rebuild/cross-$cpu.jsonl"
done
```

For a new capture use the [build prerequisites](../sparse/README.md#reproduce)
including Rust 1.100.0, protoc 35.1, Valgrind and the pinned C sources.
Set `UPB_INCLUDE` to the absolute `protobuf-4.35.1-release/libupb` directory.
Choose two quiet CPUs. The main schedule uses every ordering of the original
Rust executable, the same executable again, revised Rust and C upb. The
separate controls rotate the three Rust launches. CPU 2 ran the main
comparison with no increase in throttling between [start](pre) and [end](post).

```bash
export CPU=2 SECOND_CPU=1
bash "$d/replay.sh" "$tmp/capture"
```

Use `--check` after the output path to stop after building and checking
the wire, allocations and instruction totals. Run
`bash "$d/capture.sh" "$tmp/capture"` once on that fresh build to add the
timing comparisons. To probe sensitivity to path length, build a second
copy with `--check` in a different directory. Give both output paths to
the [four-way driver](rebuild/cross.py). The exact code addresses may
differ from those recorded here.

```bash
bash "$d/replay.sh" "$tmp/rebuild-with-a-longer-path" --check
taskset -c "$CPU" python3 -B "$d/rebuild/cross.py" --capture \
    "$tmp/capture" "$tmp/rebuild-with-a-longer-path" > "$tmp/cross.jsonl"
python3 -B "$d/rebuild/cross.py" "$tmp/cross.jsonl"
```
