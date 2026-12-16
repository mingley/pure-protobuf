# Was the server worker running while a deferred handler waited?

**Yes, for most of the measured time.** On two eight-slot captures the
worker used **74.90% and 95.32%** of the time between the end of a
depleted service poll and dispatch of its tagged Tokio wake for later
slow calls. In all **965** observed deferrals the same OS thread ended
the poll and dispatched the wake. By the next poll, **525** handlers
were on another thread.

These are fresh [RX-10t](../../rx-10t/reader/README.md) launches at
[525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3).
They test the [earlier dispatch hypothesis](../dispatch/README.md).
The old recordings lack the required CPU samples. No production code changed.

## Deferred pbrs calls

Each traced launch selected the 21 slowest first replies out of 2,048,
breaking ties by stream ID. Exclude the first eight stream IDs to get
the later calls. Each capture has four launches per server per arm.

| Observation in the new trace | [First](results.gz) | [Repeat](repeat.gz) |
| --- | ---: | ---: |
| All deferrals in 8,192 pbrs calls | 402 | 563 |
| Different worker at the next poll | 192 | 333 |
| Deferred among later slow calls | 44 / 68 | 55 / 73 |
| Median wait per selected deferral, µs | 1,086.04 | 923.67 |
| Median worker CPU per selected deferral, µs | 768.69 | 923.62 |
| Median per-call CPU share | 66.10% | 100.00% |
| Distinct waits after merging overlaps | 11 | 28 |
| Worker CPU / elapsed worker time, ms | 10.261 / 13.699 | 34.403 / 36.090 |

To avoid counting work twice, merge overlapping waits only within
the same launch and worker. Use the CPU samples at the endpoints of
each merged interval. Divide the sum of those CPU increments by the sum
of those intervals. Time on different workers can overlap.

All 12 selected waits with less than half their time on CPU occurred
in the first block. Six overlapped for 836.58 µs on one worker, six
for 1,617.39 µs on the other. These calls share delays. The clocks
cannot separate preemption from blocking or identify what ran on CPU.
The [clock brackets](BUILD.md#what-the-clocks-measure) preserve this
classification even when using the largest plausible CPU share.

## How much did the probes change the measurements?

Within each block, divide the indicated launch by its control, then
take the median. Each cell shows first capture / repeat. The new and
old traces use the **same native Prost client binary**. Only the server
binary changes between those arms. Launch CPU includes both processes,
setup and trace snapshots.

| Server and comparison | First p99 | Final p99 | RPC/s | Launch CPU |
| --- | ---: | ---: | ---: | ---: |
| pbrs, identical stock repeat / stock | 1.693 / 1.903 | 1.726 / 1.917 | 1.039 / 0.800 | 0.959 / 1.424 |
| pbrs, new trace / stock | 1.515 / 1.022 | 1.529 / 1.020 | 0.892 / 0.770 | 1.219 / 1.468 |
| pbrs, new trace / old trace | 1.225 / 0.832 | 1.292 / 0.864 | 1.032 / 0.941 | 1.013 / 1.124 |
| Tonic, identical stock repeat / stock | 1.103 / 0.780 | 1.081 / 0.783 | 1.016 / 0.988 | 1.013 / 0.984 |
| Tonic, new trace / stock | 1.397 / 0.906 | 1.500 / 0.920 | 0.767 / 1.116 | 1.355 / 0.947 |
| Tonic, new trace / old trace | 1.260 / 0.848 | 1.296 / 0.789 | 0.889 / 1.241 | 1.056 / 0.883 |

All 131,072 closed-loop RPCs succeeded. Both captures recorded zero
quota throttles. All 65,536 traced calls joined across both sockets.
The uninstrumented repeats varied sharply. Even the direction of the
change in traced first p99 reversed. These short runs cannot support
a speed comparison or scheduler change. The next question is which
tasks consumed the worker CPU. One-slot and paced controls, cancellations,
client task wake and decode, and independent-host tests are still open.

## Replay

From the repository root, use Python 3.11+ and run

```bash
d=docs/evidence/rx-10v/wake
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/test_wake.py"
python3 -B "$d/wake.py" report "$d/results.gz"
python3 -B "$d/wake.py" report "$d/repeat.gz"
```

See [build and capture](BUILD.md) for source pins, raw verification,
clock bounds and launch settings. The report includes positive server
writes by traced arm, timing ranges and successful call totals.
