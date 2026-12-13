# How late is the gRPC generator with no RPCs?

**SB-27i · December 13, 2026 · dev-loop** · [Try the command](../../../rpc-bench/README.md#is-the-generator-late-before-doing-any-rpc-work)
· [Replay all 16 runs](#replay-the-results)

At **8,000 arrivals/s**, one task is due every 125 µs. With a single
client CPU and immediately ready tasks, median scheduling lag was
**552–592 µs**. All four runs completed every task. The generator
can fall several slots behind even without a connection, codec or server.

In separate RPC runs without offer tracing, scheduling lag p50 reached
**60.8–75.8% of completion p50**. This exceeds the [10% limit](../../benchmark-contract.md#41-coordinated-omission-prevention)
on all eight runs. Keep the endpoint ranking open. Neither removing
tracing nor changing only the ready-task process affinity resolved the lag.

## What the control measures

[`load-control`](../../../rpc-bench/src/load_control.rs) uses the same
[open-loop scheduler](../../../rpc-bench/src/load.rs) as `load`. The timer,
nonblocking permit check, task spawn, first poll, timeout wrapper, sample
collection and drain still run. The future is immediately ready. No RPC
is sent. The report contains task counts and scheduling lag. Subtracting
its percentiles from another run would mix different calls and workloads.

The [driver](measure.py) ran a pair of controls before and after each
block of four client and server pairings. The table lists runs in
chronological order for each CPU setting. Both used two Tokio workers.

| Allowed logical CPUs | Rejected out of 4,096 | Lag p50 (µs) | Lag p99 (µs) | Whole-process CPU (ms) |
| --- | --- | --- | --- | --- |
| 1 | 0, 0, 0, 0 | 592, 568, 552, 554 | 1,911, 1,147, 1,077, 1,079 | 17.33, 34.37, 18.85, 18.51 |
| 1 and 2 | 0, 0, 0, 5 | 619, 583, 584, 635 | 1,971, 1,143, 1,527, 2,157 | 22.35, 27.97, 25.10, 57.44 |

CPU is the change in user plus system time for waited-for children around
each control. It includes `taskset`, setup, JSON reporting and teardown.
The schedule spans about 512 ms. The run with five rejections exited
with status 1 and retained all its counts. No transport work contributed
to these CPU observations.

## Same schedule with an RPC peer

Each client and server ran in its own process. The client was pinned to CPU 1
and the server to CPU 4. Both used two Tokio workers. The [earlier trace](../grpc-offer-completion/README.md)
supplied the settings and both run orders. The driver removed `--trace-offers`
and retained the first-reply observation, 32 verified sequential warmups,
32 slots, one plaintext connection and a spawned producer with queue depth
eight. Both implementations checked one 1 KiB request and four 1 KiB replies
in full using the same seeded data and Prost codec.

Each run offered all 4,096 scheduled calls. Of 32,768 offers, 229 were
rejected locally. All admitted RPCs succeeded. Each run with rejections
exited with status 1. Throughput uses elapsed time through drain. The lag
median includes rejections. Completion percentiles start at scheduled send.

| Block | Client → server | Rejected | Successful/s | Lag p50 (µs) | End p50 (µs) | End p99 (µs) | Lag p50 / end p50 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Native → Native | 3 | 7964.8 | 713 | 940 | 2,691 | 75.8% |
| 1 | Tonic → Native | 22 | 7944.4 | 802 | 1,250 | 4,526 | 64.2% |
| 1 | Tonic → Tonic | 0 | 7979.9 | 694 | 1,009 | 1,879 | 68.7% |
| 1 | Native → Tonic | 0 | 7982.1 | 716 | 972 | 1,773 | 73.7% |
| 2 | Native → Tonic | 41 | 7912.6 | 703 | 1,029 | 2,357 | 68.3% |
| 2 | Tonic → Tonic | 163 | 7674.7 | 808 | 1,330 | 12,593 | 60.8% |
| 2 | Tonic → Native | 0 | 7986.7 | 726 | 1,047 | 1,900 | 69.3% |
| 2 | Native → Native | 0 | 7989.9 | 716 | 948 | 1,658 | 75.5% |

## Replay the results

Use Python 3.12 at the repository root. The [replay](replay.py) checks
the [capture](cells.json.gz) against the binary and driver hashes,
expected jobs, payload checks, offer counts, exit codes, latency populations
and elapsed-time throughput. It rejects traces and partial schedules.

```sh
study=docs/evidence/grpc-generator-control
python3 -B "$study/test_replay.py"
python3 -B "$study/replay.py"
```

To repeat on Linux, use [the tested source](https://github.com/mingley/pure-protobuf/commit/299ea6771f9081de6f4063a5b92cbcc3fcd4674b)
with the study scripts from this checkout. The shared x86-64 host allowed
CPUs 1, 2 and 4 under a four-CPU quota. CPU affinity did not reserve these
cores. The release build used Rust 1.100.0, protoc 35.1, Tonic 0.14.6 and
Prost 0.14.4. Use a normal build without allocation or tracing hooks.

```sh
study="$PWD/docs/evidence/grpc-generator-control"
work=$(mktemp -d)
git archive 299ea6771f9081de6f4063a5b92cbcc3fcd4674b | tar -x -C "$work"
manifest="$work/rpc-bench/Cargo.toml"
cargo build --release --locked --manifest-path "$manifest" --target-dir "$work/build" --bin rpc-bench
bin="$work/build/release/rpc-bench"
python3 -B "$study/measure.py" "$bin" "$work/cells.json.gz"
python3 -B "$study/replay.py" --binary "$bin" --input "$work/cells.json.gz"
```

The [CLI tests](../../../rpc-bench/tests/load_shapes.rs) also check
the fixed-seed 11-arrival Poisson window, a short count, an overdue
schedule that hits the catch-up cap and invalid combinations of options.

```sh
cargo test --locked --manifest-path rpc-bench/Cargo.toml --test load_shapes generator_control
```

## What to test next

The scheduler calls [Tokio 1.53.1 `sleep`](https://docs.rs/tokio/1.53.1/tokio/time/fn.sleep.html)
when the next arrival is in the future. Its millisecond granularity
makes shorter waits worth investigating. This experiment does not isolate
the timer from executor and host scheduling. A [separate timer worker](../grpc-constant-pacing-20261211/README.md)
previously reduced some bursts but increased CPU and worsened low-rate
tails. Keep that negative control.

Under RX-10, compare waiting for the same absolute arrivals on the load
driver with the current delay. Preserve the permit checks, cancellation,
drain and worker paths. Count any extra pacing CPU. Require headroom on
isolated cores and repeat with both endpoints before changing defaults.
Transport CPU, allocations, TLS and independent-host capacity remain open.
