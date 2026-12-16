# Can the client keep up at a lower streaming rate?

**Hold server comparisons.** At 500 offers/s the client rejected 103
calls before dispatch. At 50 offers/s it admitted every paced call,
but 15 of 36 launches exceeded the scheduling lag budget. No timing
cell passed all six blocks.

RX-10s · December 16, 2026 · [Stock 525860a](https://github.com/mingley/pure-protobuf/commit/525860a3da24bd3d6e6dfd247827aec976c593e3) · [Reproduce](BUILD.md) · [Previous trial](../rx-10r/README.md)

## Full timing runs

| Traffic | Offered | Completed | Client rejections | All calls succeeded | Within maximum lag budget |
| --- | ---: | ---: | ---: | ---: | ---: |
| Burst, 500/s | 23,040 | 22,937 | 103 | 26/36 launches | 0/36 launches |
| 10 ms between replies, 50/s | 2,304 | 2,304 | 0 | 36/36 launches | 21/36 launches |

The [timing capture](timing.gz) retains all 72 launches and every
rejection. Every dispatched RPC completed successfully with four
verified replies. No arrival was omitted. The native client used one
connection with up to eight calls in flight. We ran the same native
server twice and Tonic 0.14.6 once per block in all six orders. All
processes used one stock release executable, Prost and deterministic
1 KiB bodies.

The [lag limit](../../benchmark-contract.md#41-coordinated-omission-prevention)
is 10% of completion p50. Even **median** scheduling lag exceeded that
limit in every fully admitted burst launch. Among paced launches, all
36 passed at the median, 30 at p99 and 21 at maximum lag. The screen
requires maximum lag within budget for every launch in a cell.

## What changes when the server stays the same?

Client rejections out of 3,840 offers per arm and slot count in the
burst runs show why a repeat matters.

| Server response slots | Native | Same binary again | Tonic |
| ---: | ---: | ---: | ---: |
| 1 | 4 | 32 | 25 |
| 8 | 31 | 11 | 0 |

At 500/s, eight arrival intervals span 16 ms. Maximum scheduling lag
exceeded 16 ms in only four of the ten launches with rejections, and
in one fully admitted launch. Launch totals cannot tell us how many
tasks still held permits at a particular rejection.

## Separate observation runs

The [shorter diagnostic](writes.gz) completed all 5,184 offers. It
recorded the client admission decision, task start and finish and the
server's HTTP/2 writes. No burst launch passed even the median lag
screen. For the eight-slot burst the median number of nonempty DATA
frames per RPC was **1.000** in each arm. That count cannot tell us
when the driver first wrote the bytes. These shorter runs do not
replace the failed timing controls.

Both captures used CPUs 0–3 on a shared AMD EPYC 9V74 VM running Linux
6.18.64 with a four-CPU quota. Neither capture recorded CPU throttling.
The replay displays throughput, first and final p99 and lifetime CPU per
call for groups where every RPC completed. CPU includes process startup
and shutdown. The separate probe reports socket writes per call. These
values diagnose the fixture and cannot establish a transport speedup.

Next, run a [generator control](../grpc-generator-control/README.md)
on the same CPU placement and capture all 640 offers with admission
tracing in a separate diagnostic. Determine whether the eight permits
are held by tasks waiting to start or by work already in progress.
Keep the production batching policy unchanged.

## Replay offline

From the repository root with Python 3.11+, verify the [hashes](SHA256SUMS)
and check both captures. No build or network is needed.

```bash
d=docs/evidence/rx-10s
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/test_fixed.py"
python3 -B "$d/test_offers.py"
python3 -B "$d/replay.py" "$d/timing.gz"
python3 -B "$d/replay.py" "$d/writes.gz" --writes
```
