# Where did a slow gRPC call spend its time?

**SB-27h · December 13, 2026 · dev-loop.** [Trace one run](../../../rpc-bench/README.md#diagnose-rejected-offers)
or [replay the ten recorded cases](#replay-the-capture). This diagnostic
matches each scheduled offer to its own task. It does not measure the server
in isolation.

**Keep the server implementation unchanged on this evidence.** At 8,000
offers/s, client scheduling lag p50 was 59.3–78.5% of completion p50 across
both orders of all four client/server pairs. Every run exceeded the
[10% generator limit](../../benchmark-contract.md#41-coordinated-omission-prevention)
even at the median. Tracing also adds work.

In the second Tonic-to-Tonic run, the call at p99 took 25.894 ms from
scheduled send. The client was already **23.758 ms late before checking
for a free slot**. It waited another 0.159 ms to start the task and spent
1.977 ms after dispatch. That last interval includes the client, transport,
server, response validation and any further scheduling delays.

## Which calls exceeded 5 ms?

The [8,000/s workload](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/rx-10d/README.md) sends one request and reads
four replies. All 32,768 arrivals were offered. Of these, 647 could not
get a permit. Every admitted RPC succeeded. Among the 32,121 completions,
207 took more than 5 ms. This is a per-call diagnostic using the same
threshold as the earlier p99 budget.

| First matching condition for a completed call | Calls | Replay column |
| --- | ---: | --- |
| Already over 5 ms when offered | 53 | `late_offer` |
| Crossed 5 ms by the first task poll | 12 | `late_start` |
| Started within 5 ms but took over 5 ms after dispatch | 42 | `long_rpc` |
| Each part was at most 5 ms and together they exceeded 5 ms | 100 | `combined` |

A run can have some slow calls and still meet a p99 budget. The table
below shows **one actual call per run**, selected by elapsed time from
the schedule. The last three columns add to its p99 within rounding.
The rejection column includes every failed permit check. The lag median includes rejections.

| Block | Client → server | Rejected | Lag p50 / end p50 | End p99 (ms) | Before offer (ms) | Offer to start (ms) | After start (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Native → Native | 104 | 71.1% | 7.381 | 1.583 | 1.746 | 4.053 |
| 1 | Tonic → Native | 36 | 59.3% | 4.654 | 0.781 | 0.021 | 3.852 |
| 1 | Tonic → Tonic | 20 | 64.1% | 4.012 | 2.245 | 0.131 | 1.636 |
| 1 | Native → Tonic | 0 | 76.3% | 1.692 | 1.392 | 0.015 | 0.285 |
| 2 | Native → Tonic | 0 | 76.5% | 1.671 | 1.373 | 0.092 | 0.205 |
| 2 | Tonic → Tonic | 477 | 68.3% | 25.894 | 23.758 | 0.159 | 1.977 |
| 2 | Tonic → Native | 0 | 68.1% | 2.044 | 1.646 | 0.005 | 0.392 |
| 2 | Native → Native | 10 | 78.5% | 2.901 | 0.091 | 2.094 | 0.716 |

**Slow-service control.** In block 3 a Tonic server inserted a 10 ms gap
between each pair of replies. At 2,000 offers/s that needs at least 60
in-flight calls. Each client had 32 slots, rejected 128 of 256 offers and
completed the other 128. All 256 completions exceeded 5 ms after dispatch.
Median completions were 34.000 ms with Tonic and 34.159 ms with the native
client. The CLI returned failure for every run with rejections.

## Replay the capture

From the repo root, with Python 3.12 and no build required, run

```sh
study=docs/evidence/grpc-offer-completion
python3 -B "$study/test_replay.py"
python3 -B "$study/replay.py"
```

The [replay](replay.py) checks the [raw capture](cells.json.gz), workload,
payload checks, exit status, trace coverage and offer order. It reconstructs
the service and schedule-relative distributions from each completion
and checks their population, mean, extrema, p50 and p99. When every offer
was admitted it also checks lag p50, p99 and maximum. Rejected offers use
a different lag timestamp after the rejection callback. `lag_p50_pct` is
the ratio of the two reported medians.

## Repeat on Linux

Use [the measured benchmark source](https://github.com/mingley/pure-protobuf/commit/e283f110f0e41d6c1879c6d9a635e9de2795e1b3)
and the scripts from this checkout. The [driver](cases.py) uses the
[earlier capture tools](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-offer-trace-20261211/capture.py).
One Linux x86-64 host ran both processes, each with two Tokio workers.
The client was pinned to CPU 1 and the server to CPU 4 under a four-CPU
quota. The host was shared. The optimized build used Rust 1.100.0,
protoc 35.1, Tonic 0.14.6 and Prost 0.14.4.

Each run used one plaintext connection, identity compression, 32 verified
warmups, 32 slots and a spawned producer with queue depth eight. Both
endpoints checked all bytes of the 1 KiB request and four 1 KiB replies
using the same seeded data. Block 2 reversed block 1. The first two blocks
each used 4,096 arrivals per pairing without an intentional reply gap.

```sh
study="$PWD/docs/evidence/grpc-offer-completion"
work=$(mktemp -d)
git archive e283f110f0e41d6c1879c6d9a635e9de2795e1b3 | tar -x -C "$work"
manifest="$work/rpc-bench/Cargo.toml"
cargo build --locked --release --manifest-path "$manifest" --target-dir "$work/build" --bin rpc-bench
bin="$work/build/release/rpc-bench"
python3 -B "$study/cases.py" "$bin" "$work/cells.json.gz"
python3 -B "$study/replay.py" --input "$work/cells.json.gz" --binary "$bin"
```

## Test the boundary

On `7d58f27` the [CLI regression](../../../rpc-bench/tests/load_shapes.rs)
found no per-call outcome. The updated trace records the actual finish at
the same instant as the ordinary latency sample. The [unit tests](../../../rpc-bench/src/load.rs)
force a late offer, out-of-order finishes, two timeout paths and cleanup
before and after the first poll. The capture covers successes and rejections.
It cannot substitute for the error and cancellation tests.

```sh
cargo test --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench \
  --test worker --test fairness --test tonic_fairness --test load_shapes
```

**Next under RX-10.** Check timer delay with a generator-only control
on isolated cores, then repeat without tracing at the same offered rates.
Require matched admissions and generator headroom before attributing
a difference to the transport. Compare CPU and allocations in separate
runs. These traces establish no latency or throughput advantage, independent
host performance, TLS results or production qualification.
