# How much does it cost to ask for a message's wire size?

The Google-generated Rust kernel now skips the same empty fields when
sizing and writing a message. It also avoids calling a separate helper
for every scalar or packed integer. **All 26 size checks executed fewer
instructions** on both builds. The code section grew by 656 bytes
([build A](a/size.txt), [build B](b/size.txt)).

[Before · `fc37454`](https://github.com/mingley/pure-protobuf/tree/fc374543f20730088cb8b92a242a9b6b9cf033dc) ·
[After · `48fe360`](https://github.com/mingley/pure-protobuf/commit/48fe360e890a29d7167bc80dfbc7c8a548b8c3db) ·
[Kernel vs C upb](../../../benchmarks/README.md#google-wire-kernel)

## CPU per size query

Both Rust revisions ran on the same AMD EPYC 9V74 host.
The [generated consumer](../../kernel-packed/probe.rs) parses the
message once and calls `serialized_len()`. Each time is the median CPU cost
per query in ns across 24 processes. The unchanged binary ran twice in each group.
The ratio is the median paired before / after CPU. “Faster” counts
pairs in which the revised Rust program used less CPU.

| Input and timer | Before | Before again | After | Ratio | Faster |
| --- | ---: | ---: | ---: | ---: | ---: |
| Empty message | 33.00 | 32.87 | 10.49 | 3.15× | 24/24 |
| 256 fixed32s | 35.94 | 36.70 | 14.87 | 2.42× | 24/24 |
| Two long integers | 39.34 | 39.79 | 19.38 | 2.06× | 24/24 |
| One negative and ten small integers | 63.94 | 62.82 | 31.94 | 2.01× | 24/24 |
| Signed fixed64 and trailing bytes | 38.44 | 38.48 | 17.91 | 2.15× | 24/24 |
| 120 packed int64s | 395.40 | 398.19 | 203.10 | 1.88× | 24/24 |
| Mixed arrays | 68.90 | 69.31 | 61.61 | 1.10× | 23/24 |
| 64 scalar fields | 371.33 | 369.83 | 288.03 | 1.28× | 24/24 |
| 120 int64s · one call, size only | 440.59 | 439.47 | 250.29 | 1.74× | 23/24 |
| 120 int64s · one call, original | 397.42 | 398.19 | 261.35 | 1.48× | 24/24 |

The first eight rows time [blocks of 1,024 queries](../../kernel-packed/control.rs).
The last two put a timer around each query. The original consumer can
also write. The size-only consumer always queries size. Both matter
because [earlier results](../sizing/README.md) changed direction between
the two executables. There is no clock correction. The raw results also
include a zero-call timing loop.

## Why the two changes go together

The [first change](https://github.com/mingley/pure-protobuf/commit/91644183822e0ae585c013736bc137bb0b9958ac)
inlined the per-item calculation. Batched CPU for 120 integers fell from
299 to 236 ns, but two long integers went from 39.43 to 40.78 ns. Both
longer checks, [A](inline/long-a2.json) and [B](inline/long-b1.json), confirmed
the slower result.

On sparse messages, the kernel still visited empty collections to find
out they contributed zero bytes.

The final change uses one field selection rule for size and write.
It preserves explicit defaults, accepts populated collections without
a presence bit, and counts unknown fields separately. In the longer
runs on [A](long-a2.json) and [B](long-b1.json), two long integers took
about 19–20 ns per query, down from 40 ns. All 24 batch pairs improved.
With a timer around each query in the original consumer, the gain was
smaller at 1.26–1.31×. The 26 write instruction counts were unchanged
within each build.

| Callgrind instructions per size query | Before | After |
| --- | ---: | ---: |
| 120 packed int64s | [4,363](base.svg) | [3,196](final.svg) |
| Two long integers | 746 | 367 |
| 256 fixed32s | 681 | 289 |
| 64 populated scalar fields | [6,887](scalar-base.svg) | [5,606](scalar-final.svg) |
| Mixed arrays, 256 per fixed-width field | 1,245 | 1,135 |

[Heap checks](check.py) cover size and write for 72 [wire inputs](../../kernel-packed/cases.py)
and five [scalar inputs](../sparse/scalar.sh), plus 139 [suffix](a/extra.txt)
and 132 [integer](a/ids.txt) writes. Requests, bytes and frees stayed the
same. The [C upb 35.1 check](../../kernel-packed/upb-write/peer.c)
verified bytes, including edited messages. All speed ratios above compare Rust revisions.

## Replay

The [schedule](../sizing/timers.py) rotates all six process orders.
Each process verifies size and bytes, warms up and times 65,536 queries.
Two release builds used different path lengths. Both ran on logical
CPUs 2 and 1, with order reversed on the second CPU
([A2](a2.json), [B2](b2.json), [B1](b1.json), [A1](a1.json)).
The [longer checks](short.py) use 262,144 single calls or 256 blocks
of 4,096 calls per process. The runs had no additional CPU throttling.

Use the [sparse write prerequisites](../sparse/README.md#reproduce),
GNU size, cgroup v2 and two quiet CPUs. From the repository root, run
the reports or rebuild with the last command. Set `FIRST_ONLY=1` to
rebuild the intermediate revision.

```sh
d=docs/evidence/kernel-packed-writes/item-size
for run in "$d/inline" "$d"; do
    python3 -B "$d/check.py" "$run"
    python3 -B "$d/../sizing/timers.py" "$run"
    python3 -B "$d/short.py" "$run"
done
CPU=2 SECOND_CPU=1 bash "$d/replay.sh" "$PWD/target/sizing"
```

[Native v35.1 conformance](native.json) passed through Edition 2023.
The [Google-generated testee](rust-out.json) still skipped text and
binary/JSON cases and failed the recommended UTF-8 extension test,
as on [the earlier revision](../sparse/rust-out.json).
