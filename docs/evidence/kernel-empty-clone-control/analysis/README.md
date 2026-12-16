# Which build lost time on empty clones?

[Per-build results](table.md) · [Original comparison](../../kernel-dictionary-clones/README.md) · [Offline replay](history.py)

**The loss at `1f71a0b` appeared on the second build.** Against `3e860a7`,
paired old / new CPU was 0.998× and 0.996× on build one for the two names
of this input. On build two it was 0.845× and 0.862×. The new executable
took more CPU than both launches of the old one in 20/24 and 16/24 orders.
The longer check reused build two and gave 22/24 and 20/24. Under jemalloc
the duplicate input showed the same split by build. The loss did not recur
at this scale for parse, one or 16 empty values, or the cycle of 26.

[The first generator](../../kernel-byte-headers/fixtures.py) encodes field 1 as
`0a 00` repeated 1,024 times. The [second generator](../../kernel-byte-payloads/controls.py)
links to the same executables. These are two separately scheduled observations
of one workload. The [driver](../../kernel-byte-payloads/copy.rs) clones a
parsed message and drops each fresh copy.

The [static-header check](../../../../src/runtime/layout.rs) verifies every
slot and returns a copy of the array, bypassing dictionary lookup. Both
revisions on both builds recorded six requests, 16,715 requested bytes
and 25,075 simulated instructions per `b1024-0` clone. Only this name has
an instruction profile. In the [preceding study](../../kernel-payload-lifetime/README.md)
both builds improved with unchanged instruction counts. The [original static
check](../../kernel-independent-bytes/README.md) improved CPU even as the
instruction count rose. Aggregate counts cannot isolate branch behavior,
code placement, allocation time or drop time.

## Reading the tables

Each timing estimate uses 24 [process orders](../../kernel-packed-decode/timing.py).
CPU ns are medians after division by `256 × n`. Ratios are medians of
within-order ratios. Values above 1 favor new Rust. Brackets give the
inclusive quartiles. The rerun gap is the median of
`2 × |old − rerun| / (old + rerun)` across orders. The wall column compares batch medians. Ir comes from
separate Callgrind runs. All measurements are from one shared host.

The [replay commands](../../kernel-dictionary-clones/README.md#rebuild-the-comparison)
assign builds one and two to CPUs 2 and 1. They assign the longer run to CPU 2
with four operations per batch instead of one. Affinity, batch size and
build therefore vary together. The [first](../../kernel-dictionary-clones/first/clone/pins.sha256)
and [second](../../kernel-dictionary-clones/repeat/clone/pins.sha256) Rust
digests differ. A digest cannot tell which machine instructions changed.
Cross both builds over both CPUs at fixed batch size and retain disassembly
and branch counters before attributing the loss to a particular loop.

Replay the archived data from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-empty-clone-control/analysis
python3 -B "$d/history.py" | diff -u "$d/table.md" -
```
