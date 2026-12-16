# Where does the first streaming reply wait?

**With one response slot, most of the delay was between taking the first
reply off the channel and submitting DATA to HTTP/2.** That step accounted
for over half the measured gap in 159 of 189 selected pbrs calls.
With eight slots it typically took about 1 µs.

[First capture](results.gz) · [Repeat](repeat.gz) · [Observer](BUILD.md) ·
[Server benchmarks](../../benchmarks/README.md#grpc-with-the-same-codec)

## First reply on later slow calls

Each cell gives medians from two runs in µs. The **gap** starts once both
the producer and the response HEADERS write have started. It ends at the
first write carrying DATA payload. The last column measures the full
receive-to-submit step, including work that overlaps the HEADERS write.

| Slots | Server | Calls | Gap | Receive to DATA submission |
| ---: | --- | ---: | ---: | ---: |
| 1 | pbrs | 96 / 93 | 169.02 / 147.87 | 139.29 / 97.66 |
| 1 | Tonic | 100 / 84 | 11.78 / 13.35 | 0.35 / 0.40 |
| 8 | pbrs | 65 / 35 | 26.53 / 17.70 | 0.99 / 0.92 |
| 8 | Tonic | 99 / 83 | 16.08 / 7.18 | 0.81 / 0.75 |

At one slot, the first nonempty DATA frame carried at least two replies
in 188/189 pbrs calls and 0/184 Tonic calls. Tonic had already submitted
DATA when the gap began in 124/184 calls. All 189 pbrs calls crossed
connection polls between receive and submission. Within that step,
median wall time **inside** connection polls was 133.59 / 91.88 µs,
compared with 8.18 / 6.26 µs **between** polls. These times can include
work for other streams and preemption.

**Next experiment.** Time the [first refill yield](../../../pbrs-grpc/src/server/drain.rs#L1138)
and work for other streams before the first flush. Compare an earlier
flush with the unchanged server. Keep eight slots, paced producers and
backpressure as controls. Measure writes, throughput and both p99s before
changing batching.

## Untraced controls

Each run used [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
with a native Prost client and either pbrs or Tonic 0.14.6. One loopback
connection carried eight concurrent calls with two Tokio workers per
endpoint. Each call sent a 1 KiB body and received four 1 KiB replies.
All 147,456 calls per run passed status, count and length checks.
Each run included 49,152 traced calls, all joined by stream ID.

Six blocks rotated the stock executable, its identical repeat and the
instrumented build. The table pairs untraced pbrs and Tonic launches in
the same block. Throughput is median pbrs/Tonic RPC/s for each run.

| Slots | Stock | Identical repeat | Tonic lower first p99 | Tonic lower final p99 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1.069× / 0.959× | 0.954× / 1.048× | 12/24 | 11/24 |
| 8 | 0.844× / 0.751× | 0.962× / 0.845× | 24/24 | 23/24 |

No untraced pair reached 1.5× throughput. With one slot, pbrs first p99
under tracing was 1.178× / 1.070× stock, while the identical repeat was
1.441× / 0.988× stock. This short closed-loop check measures p99 at each
server's achieved rate. Tracing and host noise both affected the results.

## How to read the intervals

For each launch, retain the slowest 21 of 2,048 first replies, breaking
ties by stream ID. Compare the same subset as
[RX-10p](../rx-10p/README.md).
Exclude the first eight streams on each connection and any native call
whose handler ran out of Tokio budget. Tonic lacks that budget probe.
Both archives retain the other groups too.

Start each interval when both the producer and the first response HEADERS
write have started. Stop at the start of the first successful write
carrying response DATA payload. Partition that time at the start of
the first send, first channel receive and first HTTP/2 DATA submission.
A stage that finished before the start contributes zero. The four
durations add up per call. Medians across calls need not add up.

A receiver can pop the item before the producer records a successful
send. The report keeps those calls. It measures time after send return
only when the receive timestamp is later. The first DATA syscall can
carry more than one message or only part of one. Its start and return
bound when the socket accepted the first payload byte. A native
connection can complete multiple polls between receive and submission.
Time between polls excludes work in the polls themselves.

## Offline replay

Run these commands from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/rx-10q
python3 -B "$d/test_channel.py"
python3 -B "$d/check_results.py"
for name in results repeat; do
    python3 -B "$d/channel.py" --report "$d/$name.gz"
done
```

## New capture

Follow the [observer and build instructions](BUILD.md), then use the
same shell and four available CPUs.

```bash
taskset -c 0-3 python3 -B "$d/channel.py" "$out/build" --trace-only \
    --count 16 --blocks 1 --result "$out/smoke.gz"
for name in results repeat; do
    taskset -c 0-3 python3 -B "$d/channel.py" "$out/build" \
        --count 2048 --blocks 6 --result "$out/$name-raw.gz"
    python3 -B "$d/channel.py" "$out/$name-raw.gz" --compact "$out/$name.gz"
    python3 -B "$d/channel.py" --report "$out/$name.gz"
done
```

The [adapter](channel.py) extends [RX-10o](../rx-10o/README.md).
It checks the schedule, counts, stream IDs, socket writes and clock
order on every raw call before exporting. The smaller archive lets
readers check the selected calls, cutoff, launch metrics and controls.
It cannot reconstruct discarded observations.
