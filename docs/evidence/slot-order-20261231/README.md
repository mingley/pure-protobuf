# Opening HTTP/2 streams in arrival order

[Raw records](samples.jsonl.gz) · [Driver and report](run.py)

At the peer's stream limit, every freed slot used to wake all waiting
requests, and whichever ran first took it. The [admission trace](../scheduling-20261219/readers/overtakes/)
showed later requests passing 97.7% of blocked ones at 1,024 calls in
flight. That race is the client's first-reply tail.

[a6977043](https://github.com/mingley/pure-protobuf/commit/a6977043) grants
each freed slot to the oldest waiter, and later requests queue behind it.
A held slot cannot be stranded.

- Canceling a granted request passes its slot to the next waiter at once.
- A grant not claimed within one to two 10 ms periods passes on. The
  driver runs this timer only while a slot is held. The skipped request
  keeps its age and goes first when it polls again.
- If the peer lowers its limit, a granted request returns to the front.
- Connection errors and stream ID exhaustion still wake every waiter.

The earlier [ordered wakeups](../scheduling-20261219/readers/ordered/)
and [probes](../scheduling-20261219/readers/challenge/) woke the oldest
request but left the slot open to anyone.

## Fixed Tonic server

Medians of six two-second blocks. One connection, 256 stream slots, Prost,
two 64-byte replies 10 ms apart except in `no-gap`. In flight: 128
(`below`), 512 (`double`, `no-gap` and scheduled) and 1,024 (`quad`).
Scheduled offers per second: 6,500 (`light`), 17,000 (`scheduled`) and
25,000 (`overload`). Times are ms. `before` is cd51c093. Shared Intel Xeon
at 2.1 GHz, four vCPUs, two per endpoint, Tonic 0.14.6, Rust 1.100.0.
The table measures the change on cd51c093, before its rebase. The
[repeat](#repeat-on-the-landed-build) measures the build on main.

| Load | Client | RPC/s | vs before | vs Tonic | CPU µs | First p50 | First p99 | End p50 | End p99 | Dropped offers |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 10,809 | 1.000× | 1.011× | 31.99 | 0.56 | 1.73 | 11.77 | 13.34 | 0 |
| below | after | 10,780 | 0.997× | 1.008× | 32.15 | 0.59 | 1.82 | 11.77 | 13.50 | 0 |
| below | tonic | 10,674 | 0.989× | 1.000× | 43.97 | 0.75 | 2.43 | 11.89 | 13.81 | 0 |
| double | before | 20,515 | 1.000× | 1.045× | 40.67 | 9.58 | 64.73 | 20.85 | 76.04 | 0 |
| double | after | 20,047 | 0.978× | 1.020× | 31.13 | 14.00 | 18.47 | 25.24 | 30.10 | 0 |
| double | tonic | 19,701 | 0.957× | 1.000× | 39.62 | 14.51 | 19.64 | 25.71 | 31.25 | 0 |
| quad | before | 20,644 | 1.000× | 1.056× | 58.78 | 26.31 | 173.35 | 37.48 | 184.48 | 0 |
| quad | after | 20,016 | 0.969× | 1.025× | 32.26 | 39.44 | 46.50 | 50.63 | 57.68 | 0 |
| quad | tonic | 19,528 | 0.947× | 1.000× | 41.52 | 40.46 | 49.40 | 51.68 | 60.76 | 0 |
| no-gap | before | 56,636 | 1.000× | 1.265× | 23.48 | 7.44 | 27.16 | 7.59 | 27.32 | 0 |
| no-gap | after | 58,058 | 1.027× | 1.279× | 23.25 | 8.41 | 13.74 | 8.52 | 14.00 | 0 |
| no-gap | tonic | 45,334 | 0.791× | 1.000× | 30.32 | 10.94 | 16.57 | 11.03 | 16.78 | 0 |
| light | before | 6,459 | 1.000× | 1.000× | 52.02 | 1.07 | 2.13 | 12.10 | 13.61 | 0 |
| light | after | 6,461 | 1.000× | 1.000× | 50.39 | 1.09 | 2.13 | 12.09 | 13.59 | 0 |
| light | tonic | 6,461 | 1.000× | 1.000× | 63.82 | 1.17 | 2.37 | 12.19 | 13.76 | 0 |
| scheduled | before | 16,893 | 1.000× | 1.000× | 34.32 | 1.42 | 2.88 | 12.57 | 14.32 | 0 |
| scheduled | after | 16,893 | 1.000× | 1.000× | 33.66 | 1.37 | 2.70 | 12.36 | 14.13 | 0 |
| scheduled | tonic | 16,897 | 1.000× | 1.000× | 47.09 | 1.50 | 3.19 | 12.52 | 14.46 | 81 |
| overload | before | 20,435 | 1.000× | 1.052× | 40.99 | 9.69 | 46.34 | 20.89 | 57.55 | 51,932 |
| overload | after | 20,322 | 0.987× | 1.047× | 34.72 | 12.09 | 16.57 | 23.27 | 27.73 | 54,080 |
| overload | tonic | 19,432 | 0.950× | 1.000× | 46.66 | 13.46 | 19.27 | 24.69 | 30.52 | 64,272 |

At 512 and 1,024 calls both p99s beat the previous client in all six
blocks. Against Tonic first-reply p99 won all six blocks at 512 and four
of six at 1,024. Client throughput beat Tonic in every closed-loop block.

The costs are real. Median latency at the limit rises because waiting is
now shared evenly. With the 10 ms pause, throughput fell 2.2% at 512 and
3.1% at 1,024, losing all six blocks to the previous client. A slot now
idles until its chosen request is scheduled. The lead over Tonic at 1,024
is 2.5%, down from 5.6%.

No scheduled case meets the [lag limit](../../benchmark-contract.md) in
all six blocks for any client, so those rows are diagnostic. Below the
stream limit they show no difference between builds.

## Repeat on the landed build

d4084e5a, same host and method, closed-loop cases only ([records](landed.jsonl.gz)).

| Load | RPC/s vs before | vs Tonic | Before first p99 | After | Tonic |
| --- | ---: | ---: | ---: | ---: | ---: |
| below | 0.991× | 1.010× | 1.75 | 1.92 | 2.57 |
| double | 0.980× | 1.022× | 63.24 | 18.10 | 19.98 |
| quad | 0.969× | 1.016× | 174.39 | 47.60 | 47.46 |
| no-gap | 1.012× | 1.229× | 28.14 | 14.46 | 16.98 |

The gain over the previous client repeats. At 1,024 calls the tail is
level with Tonic, not ahead of it.

## Queueing ahead of a free slot

Arrival order alone left each slot idle until its request's task ran.
d6d41640 lets a few of the oldest waiters assign their stream and queue it
on the connection first, so the driver opens the next stream in the poll
that closes one. The number is a tenth of the streams closed in the last
10 ms, at most an eighth of the peer limit, and zero once streams stop
finishing. The peer limit still governs what reaches the wire.

A request queued this way has sent nothing. If the connection drops first,
the call is retried on a new connection. Calls the peer received still fail
without replay. Uploads driven by the caller cannot be replayed once open,
so they do not queue ahead and wait for a real slot.

Same host and method. The previous build is current main at 67109277
([records](ahead.jsonl.gz)). The original client is cd51c093, from a
separate run ([records](ahead-original.jsonl.gz)). Times are first-reply
p99 in ms from the first run.

| Load | RPC/s vs previous | vs original | vs Tonic | Previous p99 | After | Tonic |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| below | 1.002× | 1.001× | 1.008× | 1.70 | 1.62 | 2.35 |
| double | 1.056× | 1.027× | 1.074× | 17.84 | 16.41 | 19.33 |
| quad | 1.059× | 1.039× | 1.075× | 45.72 | 40.97 | 47.99 |
| no-gap | 1.067× | 1.059× | 1.331× | 13.66 | 13.21 | 16.33 |

In the original client's run at `quad`, p99 was 174.58 before and 40.60
after, with Tonic at 47.45.

Reporting unsent requests keeps that gain. Against d6d41640, on the same
host ([records](unsent.jsonl.gz)):

| Load | RPC/s vs d6d41640 | vs Tonic | d6d41640 p99 | After | Tonic |
| --- | ---: | ---: | ---: | ---: | ---: |
| below | 0.997× | 1.006× | 1.83 | 1.76 | 2.16 |
| double | 1.000× | 1.085× | 16.45 | 16.53 | 19.66 |
| quad | 0.998× | 1.084× | 41.63 | 41.64 | 48.84 |
| no-gap | 0.982× | 1.299× | 13.39 | 13.61 | 16.25 |

## Replay

Build `rpc-bench` at cd51c093 and a6977043, then run on an idle host.

```sh
python3 -B docs/evidence/slot-order-20261231/run.py before after samples.jsonl.gz
python3 -B docs/evidence/slot-order-20261231/run.py docs/evidence/slot-order-20261231/samples.jsonl.gz
cargo test --locked -p pbrs-grpc --lib admission
```
