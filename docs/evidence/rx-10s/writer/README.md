# Did other streams delay the first write?

**Other streams sent DATA first on 35 of 100 selected pbrs calls.**
On none of those 100 did the interval from HTTP/2 DATA submission to
the first payload write account for half the first-decode latency.
These are the [RX-10q](../../rx-10q/README.md) closed-loop traces.
The [fixed-rate study](../README.md) uses a separate workload.

## Eight response slots

Use the same slowest 21 first replies per launch. Exclude the first
eight stream IDs in each connection and split out pbrs calls with a
deferred handler. Tonic has no equivalent handler probe. The columns
give median µs from DATA submission to the syscall that first wrote
payload for the selected stream. They include time before HEADERS
were written when DATA was already submitted.

| Server and capture | Calls | Preceding DATA on another stream | All | With preceding DATA | Without |
| --- | ---: | ---: | ---: | ---: | ---: |
| pbrs [first](results.gz) | 65 | 23 | 12.31 | 21.43 | 10.69 |
| pbrs [repeat](repeat.gz) | 35 | 12 | 10.67 | 22.06 | 5.32 |
| Tonic first | 99 | 73 | 30.44 | 37.22 | 19.80 |
| Tonic repeat | 83 | 49 | 20.51 | 31.58 | 2.05 |

A preceding syscall must start after or at submission, carry DATA
payload for another stream and precede the target write. The
[replay](writer.py) separately counts calls overlapping submission
and writes carrying payload for multiple streams. Neither occurred
on these 100 pbrs calls. Only two crossed connection polls. Longer
intervals also leave more time for other streams to write, so these
groups cannot show how much delay another stream caused.

For 41/100 pbrs calls, over half of first-decode latency elapsed
**after** the server recorded the return of the write completing the
frame containing the first reply. Follow socket arrival, client driver
delivery and decoder polling next. Among the 124 other later pbrs
calls with deferred handlers, 116 spent over half their latency between
first service poll and header submission. Keep that path separate.

## Why the old fixed-rate runs stopped

The [RX-10r client](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/rpc-bench/src/load.rs#L663-L693)
checks for a free permit before spawning each call. The
[offer loop](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/rpc-bench/src/load.rs#L807-L886)
keeps the original schedule when late, so several offers may run
back-to-back. Eight admissions can hold all eight permits even while
tasks are awaiting their first poll. Permits remain held through outcome
accounting. A rejected offer increments both unstarted calls and queue
overflows. It never reaches the server.

The [two failed attempts](../../rx-10r/README.md) had one and eight
rejections. Their maximum scheduling lags were 4.162 and 6.388 ms.
At 2,000 offers/s, eight arrival periods span 4 ms. Across the 13
completed burst launches in the same two partial files, the highest
maximum was 3.119 ms. Lag runs from the due time to the first task
poll or the rejection branch. The files contain no per-offer
timestamps. We cannot tell which call was late or whether client
scheduling, service time or both kept the permits occupied.

## Offline replay

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/rx-10s/writer
python3 -B "$d/rejections.py"
python3 -B "$d/test_writer.py"
python3 -B "$d/writer.py"
```

The compact files store stream IDs, accepted DATA payload sizes,
intervening write bounds, concurrent first submissions and native
poll gaps for the selected calls. Replay joins them to RX-10q by
launch and stream. Full socket traces stay local. To export fresh
records after the [RX-10q capture](../../rx-10q/README.md#new-capture),
use the matching raw and compact files from the same run.

```bash
for name in results repeat; do
    python3 -B "$d/writer.py" "$out/$name-raw.gz" "$out/$name.gz" "$out/$name-writes.gz"
done
```

Export verifies every raw join against its matching compact capture
before collecting frame fragments. It excludes frame headers from the
payload even when a short write splits a frame.
