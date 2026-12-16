# What held the eight client permits?

**All six rejected offers found eight calls that had already started.**
At the timestamp just before the admission check, none of the eight
had recorded a finish. Four rejections had all eight calls provably
active through the decision. For the other two, calls could have
finished before their permits were released.

RX-10t · December 16, 2026 · [Full admission trace](offers.gz) ·
[Build and clocks](BUILD.md) · [Client delivery trace](reader/README.md)

## Why the server comparison stays open

The [earlier timing run](../rx-10s/README.md) rejected 103 offers.
This later run traced every offer with the same client and server
binaries and rejected six. The captures differed too much to attribute
the earlier failures to the same mechanism or to measure observer cost.

| Production and server slots | Offers per run | Rejected, timing / traced | Launches meeting lag limit, timing / traced |
| --- | ---: | ---: | ---: |
| Burst, 1 | 11,520 | 61 / 6 | 0 / 0 |
| Burst, 8 | 11,520 | 42 / 0 | 0 / 0 |
| 10 ms gap, 1 | 1,152 | 0 / 0 | 9 / 17 |
| 10 ms gap, 8 | 1,152 | 0 / 0 | 12 / 17 |

Each row covers 18 launches per run. All 25,338 admitted calls in the
trace completed with four checked replies and successful status. The
six rejections occurred on three one-slot native launches. No offers
were omitted. Neither capture recorded CPU quota throttling. All
33 fully admitted burst launches in the trace missed even the median
lag screen. The [full screen](../rx-10s/BUILD.md) requires every
launch to pass, including maximum lag within 10% of completion p50.

## Check the six rejections

| Block and native arm | Offer indexes | Already active at check | Active throughout the decision window |
| --- | --- | ---: | ---: |
| 0, baseline | 423–425 | 8 each | 8 each |
| 4, baseline | 263 | 8 | Unresolved |
| 4, repeat | 621 | 8 | 8 |
| 4, repeat | 622 | 8 | Unresolved |

Indexes start at zero. Consecutive rejections can observe the same
eight calls. The [clock bounds](BUILD.md#read-the-events) allow for a
task finishing between the permit snapshot and the decision.

## Where did scheduling time go?

| Traced burst, pooled over both slot counts and all three arms | Events | p99 |
| --- | ---: | ---: |
| Scheduled time to client admission check | 23,040 | 2,021.839 µs |
| Admission check to first task poll | 23,034 | 85.076 µs |
| First task poll to client completion | 23,034 | 721.089 µs |

The first interval includes timer delay and work in the scheduling loop.
The second includes the permit attempt and task spawn. The third includes
client and server work and waits. Each percentile describes a separate
distribution. The last two clocks do not exist for rejected offers.

The [separate delivery study](reader/README.md) uses a different
closed-loop workload. Its calls cannot be joined to these offers.
Before changing the scheduler, repeat the full admission control
alongside uninstrumented launches on an isolated host. A call waiting on
the transport still holds a permit even when its task is off CPU.

## Replay offline

From the repository root with Python 3.11+, check the saved trace
against the [timing control](../rx-10s/timing.gz). Replay reports
admission and lag for every group, and CPU, throughput and first and
final p99 for groups with complete populations.

```bash
d=docs/evidence/rx-10t
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/test_admission.py"
python3 -B "$d/diagnose.py" "$d/offers.gz"
```
