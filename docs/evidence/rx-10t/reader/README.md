# How long does the client wait after reading a reply?

**In both captures, a median of 34 other calls started and decoded
their first reply while a slow call waited after its socket read.**
This covers 18 selected pbrs calls that spent over half their latency
between receiving the complete frame and recording the first decode.
Other calls made progress in all 18 intervals. In 17, at least one
of those calls also started during the interval.

[First capture](results.gz) · [Repeat](repeat.gz) · [Build and event definitions](BUILD.md) · [Earlier write analysis](../../rx-10s/writer/README.md)

## Where the time went

From each launch, take the 21 slowest first replies out of 2,048.
Exclude the first eight stream IDs and separate pbrs handlers that
ran out of Tokio budget. Tonic has no matching budget probe.

The **after write** column counts calls that spent over half their
latency after the server recorded the write completing the first
reply's DATA frame. The last three columns count where more than half
of that remaining time elapsed. Some calls have no majority.

| Server | Capture | Selected | After write | Before read | Inside read | After read |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| pbrs | First | 34 | 16 | 7 | 0 | 9 |
| pbrs | Repeat | 62 | 21 | 11 | 1 | 9 |
| Tonic | First | 88 | 27 | 15 | 0 | 6 |
| Tonic | Repeat | 79 | 24 | 11 | 0 | 12 |

For pbrs, the 18 waits before read entry clustered in three of 12
traced launches. The 18 long waits after read return spanned nine.
During the latter waits, 2–403 other streams on the same connection
reached their first decode, with a median of 41 in each capture.
The read that delivered the first DATA payload byte and the one
completing its frame differed in 9 of 96 cases.

For the separate group with deferred handlers, 113/121 later pbrs
calls spent over half their latency between the first service poll
and header submission. Keep the server scheduling investigation open.

**Next step.** Measure when HTTP/2 makes the reply available to the
stream and when the client task next polls it. The trace cannot
distinguish protocol processing, scheduling and decoder time after
read return. It also cannot time arrival in the kernel socket queue.

## Controls

These [closed-loop runs](../../rx-10q/README.md) used the same native
Prost client against pbrs and Tonic 0.14.6 with one connection, eight
calls in flight, eight response slots and four 1 KiB replies. Each
capture completed 73,728 RPCs with 24,576 instrumented joins. The
[fixed-rate measurements](../README.md) use a different workload.

Median untraced pbrs/Tonic RPC/s was 0.762× and 0.928× in the two
captures. With identical binaries repeated, it was 1.126× and 0.806×.
Only one of 24 pairs reached 1.5× throughput. Tonic had lower first p99
in 21 pairs and lower final p99 in 20. The repeated arms varied widely.
These diagnostics cannot establish a production speedup.

## Offline replay

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/rx-10t/reader
python3 -B "$d/test_reader.py"
python3 -B "$d/check_results.py"
for name in results repeat; do
    python3 -B "$d/reader.py" report "$d/$name.gz"
done
```
