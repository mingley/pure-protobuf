# Fixed-server client CPU

[Before](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85)
is **A** and [the measured client](https://github.com/mingley/pure-protobuf/commit/41c2c2a19764dc5e10869b199115161df9f9e970)
is **B**. Lowercase **a** and **b** use the same binaries with one
Tokio worker instead of two. The server always uses A with two workers.
The [hashes](../binaries.sha256) are `base` and `final-rpc`.

All runs use Prost, one plaintext connection, eight calls in flight and
1 KiB each way. Each process has two CPUs available. Endpoint CPU masks
swap between 1–2 and 3–4. Every client warms up with 64 RPCs and times
32,768 unary or short upload calls, 8,192 ping-pong calls or 4,096 longer
streams. These are closed-loop development measurements on shared hardware.

## Read the tables

Rates show medians. Wins count blocks where the second client was faster.
Changes are medians of second/first ratios within a block. CPU and switch
counts include warmup. Positive numbers mean higher rates, more CPU,
more switches or worse p99. Only intervals with at least 10,000 calls
show p99. Voluntary and involuntary switches cover all client threads.

The Linux supervisor reads [getrusage](https://man7.org/linux/man-pages/man2/getrusage.2.html)
before and after reaping the exited client. No other child is reaped
in that interval. User and system times each matched the final procfs
reading within one tick. Server CPU uses procfs during the client's
lifetime. The throttling column in the CSV counts changes in the
cgroup's `nr_throttled` over each run.

## Identical clients

[144 samples](control.csv) use all six orders of two A and two B runs
on each CPU placement. Compare the two-run arithmetic means for each
client within a block. For each of the 24 pairs of identical clients per
workload, the gap is the larger measurement divided by the smaller minus
one. The last three columns count how often the slower client consumed
more CPU or switched more often.

144 runs · 3,342,336 successful RPCs · 0 throttled periods

| Clients | Work | First RPC/s | Second RPC/s | Wins | Rate | Client CPU | User | System | Server CPU | Voluntary | Involuntary | p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A → B | unary | 59,940 | 55,484 | 3/12 | -10.0% | +10.9% | +3.8% | +14.1% | +3.4% | +8.1% | +4.0% | +4.6% |
| A → B | client_stream × 8 | 43,175 | 48,166 | 6/12 | +7.5% | -3.7% | -9.8% | -0.1% | +5.6% | -0.6% | +10.4% | +4.9% |
| A → B | bidi_pipelined × 128 | 4,330 | 4,362 | 7/12 | +0.4% | +0.9% | +3.4% | -3.4% | +3.4% | +7.5% | +4.4% | – |

| Same client | Median rate gap | Max rate gap | Median CPU gap | Max CPU gap | More CPU | More voluntary | More involuntary |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| unary | 30.4% | 102.8% | 36.4% | 189.1% | 24/24 | 20/24 | 15/24 |
| client_stream × 8 | 16.7% | 61.8% | 18.9% | 66.3% | 22/24 | 19/24 | 17/24 |
| bidi_pipelined × 128 | 5.8% | 83.4% | 14.6% | 83.9% | 18/24 | 15/24 | 13/24 |

The unary loss with a fixed server from the [longer runs](../../../benchmarks/grpc-history.md#longer-checks-against-the-previous-native-build)
appeared again. Short uploads changed direction and pipelining was close
to even. In every same-binary unary pair the slower run used more client
CPU. Both binaries varied enough to make attribution uncertain.

## Varying the client's worker count

[192 samples](workers.csv) use all four combinations of release and
worker count per block. On each CPU placement every combination occupies
each position once and follows every other combination once. Each row
changes one variable. Wins are out of eight blocks.

[Shenango](https://www.usenix.org/system/files/nsdi19-ousterhout.pdf)
measures queueing as a signal for scheduling work across cores. Here we
vary the number of available workers and count context switches. This
cannot distinguish time waiting on the run queue from time waiting for
network I/O or a lock.

192 runs · 2,752,512 successful RPCs · 0 throttled periods

| Clients | Work | First RPC/s | Second RPC/s | Wins | Rate | Client CPU | User | System | Server CPU | Voluntary | Involuntary | p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A → a | unary | 48,491 | 97,880 | 8/8 | +85.6% | -62.6% | -68.9% | -53.7% | +0.0% | -99.0% | -73.2% | -30.2% |
| A → a | client_stream × 8 | 36,905 | 65,346 | 7/8 | +92.6% | -62.3% | -68.8% | -54.8% | -32.1% | -98.9% | -73.0% | -40.8% |
| A → a | bidi_pipelined × 128 | 5,069 | 4,017 | 2/8 | -14.9% | -27.1% | -31.0% | -26.8% | +18.6% | -48.1% | -98.2% | – |
| A → a | server_stream × 128 | 7,036 | 5,394 | 3/8 | -11.4% | -34.4% | -31.6% | -39.2% | +18.7% | +1.5% | -98.0% | – |
| A → a | client_stream × 128 | 7,874 | 5,680 | 1/8 | -28.4% | +1.0% | -41.3% | +22.0% | -31.7% | -95.9% | -60.8% | – |
| A → a | bidi × 8 | 7,590 | 8,913 | 8/8 | +17.8% | -54.4% | -65.5% | -46.4% | -7.8% | -70.6% | -93.6% | – |
| B → b | unary | 48,871 | 98,371 | 8/8 | +92.8% | -65.3% | -66.9% | -62.6% | +1.8% | -99.0% | -76.4% | -35.0% |
| B → b | client_stream × 8 | 42,469 | 64,818 | 7/8 | +58.6% | -56.3% | -68.8% | -46.0% | -28.4% | -99.0% | -58.8% | -37.9% |
| B → b | bidi_pipelined × 128 | 4,663 | 4,526 | 3/8 | -5.5% | -37.2% | -44.0% | -30.0% | +5.8% | -60.2% | -97.8% | – |
| B → b | server_stream × 128 | 7,396 | 5,473 | 2/8 | -20.0% | -40.2% | -36.0% | -42.8% | +27.0% | +8.1% | -98.9% | – |
| B → b | client_stream × 128 | 6,307 | 5,712 | 3/8 | -6.2% | -34.1% | -55.8% | -13.7% | -12.0% | -95.6% | -64.5% | – |
| B → b | bidi × 8 | 8,081 | 10,095 | 7/8 | +21.6% | -55.6% | -63.3% | -51.9% | -3.7% | -67.0% | -97.7% | – |
| a → b | unary | 97,880 | 98,371 | 6/8 | +8.7% | -7.6% | +4.5% | -13.1% | -6.5% | -9.3% | -18.9% | -10.3% |
| a → b | client_stream × 8 | 65,346 | 64,818 | 3/8 | -3.2% | +7.8% | -8.3% | +18.0% | +5.7% | -5.4% | +48.9% | -9.6% |
| a → b | bidi_pipelined × 128 | 4,017 | 4,526 | 6/8 | +6.3% | +5.9% | -10.2% | +19.0% | -13.6% | -32.1% | +21.4% | – |
| a → b | server_stream × 128 | 5,394 | 5,473 | 5/8 | +2.6% | -2.1% | -8.8% | -0.1% | -1.6% | +1.4% | -18.1% | – |
| a → b | client_stream × 128 | 5,680 | 5,712 | 5/8 | +3.3% | -4.1% | +15.7% | -9.9% | +6.5% | +24.1% | +12.9% | – |
| a → b | bidi × 8 | 8,913 | 10,095 | 6/8 | +4.5% | -3.8% | -1.3% | -4.7% | -3.4% | -1.9% | -17.0% | – |
| A → B | unary | 48,491 | 48,871 | 4/8 | -4.6% | +3.7% | +5.6% | +5.5% | -3.3% | +1.7% | -3.2% | +5.0% |
| A → B | client_stream × 8 | 36,905 | 42,469 | 5/8 | +10.9% | -9.7% | -12.0% | -5.0% | -2.4% | -2.5% | -2.5% | -6.4% |
| A → B | bidi_pipelined × 128 | 5,069 | 4,663 | 2/8 | -6.4% | +17.8% | +12.9% | +20.0% | +2.0% | -2.0% | +1.9% | – |
| A → B | server_stream × 128 | 7,036 | 7,396 | 3/8 | -3.6% | -0.7% | -2.2% | +9.8% | +3.9% | +3.0% | +89.0% | – |
| A → B | client_stream × 128 | 7,874 | 6,307 | 1/8 | -20.0% | +28.0% | +62.8% | +21.1% | -12.0% | +25.7% | +54.9% | – |
| A → B | bidi × 8 | 7,590 | 8,081 | 5/8 | +4.2% | -1.2% | +3.4% | -5.3% | -8.6% | -1.9% | -6.5% | – |

With one worker, B completed more unary calls per second in all eight
blocks. Median voluntary switches dropped from 35,713 to 341 per run.
For eight uploads the same count fell from 35,857 to 368. Both workloads
also improved on A. Long streams behaved differently. With B, reducing
the worker count hurt all three 128-message workloads. The 128-reply
case used 27.0% more server CPU despite an unchanged server.

The two-worker client comparisons also moved between runs. The most
expensive loss here was 128 uploads at −20.0% with seven losses in
eight blocks. In the earlier comparison it gained 1.3% with the same
fixed server. Recheck under independent CPU isolation. Keep the existing
runtime settings.

## Replay

Follow the [gRPC build and run commands](../../../benchmarks/running.md#grpc)
with a clean output directory per run. [The driver](repeat.py) checks
success, response sizes, masks, worker settings and sample counts.
[The report](report.py) checks the design and prints the tables.
[The first driver](https://github.com/mingley/pure-protobuf/commit/f00c14191005d8cce82cbc3f50dc39e77b8c8e99)
and [the worker variant](https://github.com/mingley/pure-protobuf/commit/fa3a8e87390d1a8848004647cab6b3d2b35e63fa)
use the same orders for the identical-client runs.
