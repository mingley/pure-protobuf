# Which socket writes ran before the handler woke?

**725 of 767 writes in the first capture and 1,879 of 2,107 in the
repeat served only RPCs the client started after the wait began.**
Draining an existing backlog cannot explain those writes.

This replays [the two RX-10v captures](../wake/README.md) at
[525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
with one connection, eight slots and four 1 KiB replies. The analysis
covers the pbrs server's 99 deferred handlers among slow first replies,
excluding the first eight requests per launch.

| While waiting for wake dispatch | [First](results.gz) | [Repeat](repeat.gz) |
| --- | ---: | ---: |
| Merged intervals on the original worker | 11 | 28 |
| Worker CPU, ms | 10.261 | 34.403 |
| Complete later connection polls | 102 | 118 |
| Writes inside those polls | 767 | 2,107 |
| Only streams queued after the wait began | 737 | 2,011 |
| Only RPCs started after the wait began | 725 | 1,879 |
| Only trailers | 205 | 307 |
| Only trailers immediately after matching DATA | 194 | 210 |

## How much of that worker's CPU could the writes explain?

The clocks give **conditional lower bounds** on the fraction of worker
CPU used within each region. Rows overlap. Each cell gives the bound at
equal clock rates and with 1% extra CPU time allowed outside the region.

| Region | First | Repeat |
| --- | ---: | ---: |
| Complete later connection polls | 82.54% / 82.46% | 95.44% / 95.40% |
| All socket writes in those polls | 33.18% / 32.72% | 37.13% / 36.51% |
| Writes only for newly queued streams | 31.03% / 30.55% | 35.20% / 34.56% |
| Writes only for newly started RPCs | 30.33% / 29.84% | 32.60% / 31.94% |
| Trailers alone immediately after matching DATA | 3.42% / 2.86% | 3.03% / 2.21% |

Merge overlapping waits within each launch and thread, from the first
depleted poll exit to the last tagged wake. Use only complete subsequent
[connection polls](../../rx-10k/prepare.py) inside the inner
[clock brackets](../wake/BUILD.md#what-the-clocks-measure). A write can
carry multiple streams. Match every fragment by [byte offset](../../rx-10o/pair.py)
and count the write once. For the two arrival tests every stream must
pass the cutoff at the **start of the merged interval**. Use the
[client start](../../rx-10o/prepare_pair.py) before scheduling the RPC
and the server's HTTP/2 queue entry separately. For the last row,
every trailer stream must have DATA bytes in the immediately preceding
write in the same poll. Fragments count, including frame headers.

For each merged interval, subtract the region's duration from the outer
wall bracket. If the thread can accrue at most one CPU ns per wall ns
outside the region, subtract that remaining wall time from sampled CPU
and floor at zero. Sum the bounds and divide by total sampled CPU.
The second calculation allows 1.01 CPU ns per wall ns. These are clock
assumptions. Direct per-write CPU remains unmeasured. [Write times](../../rx-10k/socket.c)
include probe overhead around the syscall.

Check whether those 404 trailer writes were ready before the preceding
write. Adjacency alone cannot show readiness or predict a gain. If ready,
test a vectored write that preserves frame order without copying DATA.
[Raising the copy threshold](../../rx-10k/README.md#separate-server-experiment)
lost throughput and [prioritizing trailers](../../grpc-writer-availability-20261207/terminal-grant/README.md)
hurt first-reply p99 on a different workload. Retain one and eight slots,
stock repeats, cancellation and first and final p99 controls.

## Replay

From the repository root with Python 3.11 or newer, run

```bash
d=docs/evidence/rx-10v/worker
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/test_worker.py"
python3 -B "$d/worker.py"
```

The compact files pin the matching wake records and save each selected
poll, write and stream's client start and queue time in absolute ns.
Only the original raw captures can check completeness and byte joins.
To repeat the export, put the [raw captures](../wake/BUILD.md) in
`$raw` and run `python3 -B "$d/worker.py" "$raw" "$(mktemp -d)"`.
Export revalidates all launches against the original compact records.
