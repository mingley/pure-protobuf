# Does skipping the first yield help server streaming?

**Keep the existing batching policy.** Sending a lone first reply changed
the wire traffic, but the trial used more writes in all four one-slot
burst comparisons against both native controls. The apparent p99
improvement reversed against a repeat of the identical baseline. Both
fixed-rate attempts stopped on rejected calls.

RX-10r · December 16, 2026 · [Server eaf9495](https://github.com/mingley/pure-protobuf/commit/eaf949585894c93a9e59e15edda4955ecea49b23) · [Trial patch](first.patch) · [Rebuild](BUILD.md)

## One-slot burst

[RX-10q](../rx-10q/README.md) found that many slow first replies shared
a DATA frame with later replies. The trial still checks for an immediate
refill, then skips one optional yield if the first batch contains just
one reply. It keeps the normal policy for later batches.

| Server | RPC/s | First p99 µs | Final p99 µs | Writes/RPC | DATA/RPC | First DATA held one reply |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native baseline | 22,876 | 1,008 | 1,117 | 1.652 | 2.008 | 2/512 |
| Same binary again | 24,069 | 585 | 725 | 1.633 | 2.004 | 0/512 |
| Trial | 24,353 | 713 | 1,007 | 1.836 | 2.996 | 509/512 |
| Tonic 0.14.6 | 23,115 | 1,044 | 1,261 | 4.508 | 4.000 | 512/512 |

The first three metrics are medians of four [closed-loop launches](closed.gz)
of 2,048 RPCs each. The [socket probe](writes.gz) ran separately for four
launches of 128 RPCs each. Writes count successful socket calls carrying
bytes, including HTTP/2 control traffic. DATA counts nonempty frames.
The rightmost column counts all observed first frames in this cell.

## How stable were the comparisons?

Each cell gives median paired ratios for **throughput / first p99 /
final p99**. Above 1 favors the first arm. Ratios pair launches within
each block before taking medians.

| Slots | Reply gap | Same binary vs baseline | Trial vs baseline | Trial vs same binary again | Trial vs Tonic |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Burst | 1.093 / 1.718 / 1.661 | 1.031 / 1.166 / 1.107 | 1.025 / 0.834 / 0.776 | 1.066 / 1.454 / 1.282 |
| 1 | 10 ms | 1.112 / 4.296 / 1.180 | 1.169 / 3.205 / 1.301 | 0.992 / 0.718 / 0.975 | 1.008 / 0.426 / 1.021 |
| 8 | Burst | 1.349 / 1.909 / 1.855 | 0.831 / 1.041 / 1.030 | 0.644 / 0.903 / 0.901 | 1.011 / 0.657 / 0.668 |
| 8 | 10 ms | 1.074 / 2.645 / 1.266 | 1.122 / 1.634 / 1.259 | 0.996 / 1.526 / 0.961 | 0.989 / 0.477 / 0.934 |

Even at eight slots, where the source policy is unchanged, two launches
of the baseline differed substantially. The host was shared and the start
of the closed-loop capture may overlap the last second of build cleanup.
Neither complete capture showed CPU quota throttling. The short paced
launches had only 64 calls each. These controls leave the speed impact
unresolved.

## What passed and what stopped?

All 67,584 closed-loop and 5,120 socket-probe calls completed with
matching full bodies, four replies and successful status. All arms used
one native Prost client, one plaintext loopback connection, up to eight
in flight and 1 KiB request and reply bodies. Both servers used Rust
1.100.0 with opt-level 2 and 16 codegen units on an AMD EPYC 9V74 VM,
Linux 6.18.64, CPUs 0–3 with a four-CPU quota.

Both constant-rate runs stopped in the one-slot burst at 2,000 offers/s.
In the [first attempt](fixed.gz), the baseline completed 511/512 on
launch 1. In the [repeat](repeat-fixed.gz), the trial completed 504/512
on launch 26. The client rejected the other 1 and 8 offers at its
in-flight limit. Neither run provides a valid matched-rate comparison.

Next, measure time inside the first yield and the time to resume the
drain task. Check the load generator's scheduling lag on a quiet host
before another fixed-rate comparison. Stock release builds, backpressure,
cancellation, CPU, allocations and a second host remain open.

## Replay the saved pilot

Run from the repository root with Python 3.11+. The checker verifies
[hashes](SHA256SUMS), replays the two full captures and requires the two
partial captures to fail with the recorded overflow counts. It never
counts rejected calls as successes.

```bash
d=docs/evidence/rx-10r
python3 -B "$d/test_screen.py"
python3 -B "$d/check.py"
```
