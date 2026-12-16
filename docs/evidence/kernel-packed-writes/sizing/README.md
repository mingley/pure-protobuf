# Does timing one size query at a time explain the loss?

**The result followed the executable.** The original program took longer
after the [write change](../sparse/README.md) on both builds and both CPUs.
In a second program, the same size query took less CPU whether timed
once or in batches. Timer frequency alone cannot explain the reversal.

[Before · `2f75b7a`](https://github.com/mingley/pure-protobuf/tree/2f75b7a57c42e80085072546963e6cc5d0798a47) ·
[After · `fc37454`](https://github.com/mingley/pure-protobuf/commit/fc374543f20730088cb8b92a242a9b6b9cf033dc) ·
[Workloads](../../kernel-packed/cases.py) · [Tables](../../../benchmarks/README.md)

## Sizing 120 packed int64s

The table shows median process CPU in ns per query, before → after.
Each row uses the same pair of binaries for both size-only columns.
The two builds ran on the same AMD EPYC 9V74 host.

| Build and logical CPU | Original, one call | Size only, one call | Size only, 1,024 calls |
| --- | ---: | ---: | ---: |
| [A · 2](a2.json) | 348.6 → 472.1 | 401.5 → 351.5 | 351.6 → 303.1 |
| [B · 2](b2.json) | 383.3 → 406.1 | 454.1 → 382.5 | 404.0 → 341.4 |
| [B · 1](b1.json) | 383.5 → 408.0 | 450.7 → 381.9 | 439.6 → 352.4 |
| [A · 1](a1.json) | 357.1 → 485.8 | 391.6 → 365.6 | 344.5 → 305.0 |

The [original](../../kernel-packed/probe.rs) accepts size or write at
runtime and warms up 1,024 times. The [second](../../kernel-packed/control.rs)
always calls `serialized_len()`, warms up 65,536 times and takes a block
length at runtime. Both check the size and exact wire bytes before timing
and the total after 65,536 calls. With zero calls inside the timed block,
median wall time was 20 ns. The entire empty timing loop, including
sample storage, used 52.6–55.2 ns CPU per block across all arms.
No overhead was subtracted.

The change left the size calculation untouched. Callgrind counted 4,363
instructions for this input on both revisions ([before](../sparse/base.jsonl),
[after](../sparse/final.jsonl)), with zero allocations. Other controls
include a ten-byte negative value, two long values, a trailing bytes field,
fixed32, a mixed message, an empty message and [64 populated scalars](../sparse/scalar.sh).
The paired CPU ratios on batched mixed inputs ranged from 0.95 to 1.07×.
The trial therefore gives no general sizing advantage. Different generated
machine code, placement and warmup remain possible explanations.

## Replay

The [driver](timers.py) checks all six orders of stock, unchanged stock and
revised for each case. Each file records binary hashes, CPU, wall p50 and
p99 for each block size. No additional throttling was observed. To rebuild,
follow the [prerequisites](../sparse/README.md#reproduce) on Linux with
cgroup v2 and two quiet CPUs. Run at the repository root.

```sh
d=docs/evidence/kernel-packed-writes/sizing
python3 -B "$d/timers.py"
out=$(mktemp -d)
for build in a b; do
    CPU=2 bash "$d/../sparse/replay.sh" "$out/$build" --check
    bash "$d/scalar.sh" "$out/$build"
done
for run in a2 b2 b1 a1; do
    taskset -c "${run:1}" python3 -B "$d/timers.py" --capture "$out/${run:0:1}" >"$out/$run.json"
done
python3 -B "$d/timers.py" "$out"
```
