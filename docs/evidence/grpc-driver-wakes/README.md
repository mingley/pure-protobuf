# Does the load generator need to spin?

**SB-27k · December 13, 2026 · dev-loop** · [Replay all 112 runs](#replay-without-a-build)
· [Repeat the experiment](#repeat-on-linux)

**Keep the current timer.** Removing the final spin from the experimental
driver gave no consistent client CPU savings during RPCs. Median scheduling
lag grew in all 24 comparisons with the spinning driver. No regular RPC run
passed both the scheduling and workload checks. These runs cannot establish
a performance ratio for native gRPC and Tonic.

## How much CPU did waiting cost?

Compare within the same block, rate and client/server pairing. Each build
in a matched pair admitted all 4,096 offers. The table gives median
percentage changes from the named reference to `sleep` at 8,000 offers/s.
Switch counts are for the whole client process.

| Workload | Reference | Equal admission | Client CPU | Voluntary switches | Involuntary switches | Server CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Ready tasks | `base` | 3/3 | +267.04% | +324.54% | +330.86% | — |
| Ready tasks | `spin` | 3/3 | −12.63% | −0.10% | +2.07% | — |
| Four replies | `base` | 7/12 | +68.97% | +233.68% | +7.32% | +9.41% |
| Four replies | `spin` | 4/12 | −0.81% | −0.87% | −0.77% | −3.76% |

At 2,000/s, `sleep` matched neither alternative on admission in any
RPC comparison. The two 8,000/s RPC rows cover **different subsets**.
Relative to `base`, `sleep` used 37.47–101.79% more client CPU across
the seven matches. Relative to `spin`, the change ranged from −9.02%
to +14.27%, with two increases and two decreases.

Only one RPC triplet matched across all three builds. Block 3 ran a Tonic
client against a native server at 8,000/s. With the transports held
fixed, completion p50 ranged from 73 µs to 1,052 µs. Even the lowest
median came with 15 µs of median scheduling lag. These measurements
cannot separate the pacing change from shared-host noise.

| Wait | Served/s | Lag p50 / p99 (µs) | Completion p50 / p99 (µs) | Client CPU (ms) | Server CPU (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `base` | 7,991 | 672 / 1,676 | 1,052 / 2,138 | 204 | 142 |
| `sleep` | 7,999 | 75 / 213 | 136 / 763 | 327 | 151 |
| `spin` | 8,001 | 15 / 178 | 73 / 1,193 | 286 | 115 |

## What happened to the other runs?

Each row includes all 12 RPC runs at that rate, with 49,152 offers.
The [checks below](#reading-the-counters) apply separately to every run.
Every admitted RPC completed successfully.

| Offers/s | Wait | Rejected | Workload passes | Median lag passes | Both |
| ---: | --- | ---: | ---: | ---: | ---: |
| 2,000 | `base` | 566 | 3 | 0 | 0 |
| 2,000 | `spin` | 518 | 4 | 0 | 0 |
| 2,000 | `sleep` | 370 | 3 | 0 | 0 |
| 8,000 | `base` | 1,050 | 9 | 0 | 0 |
| 8,000 | `spin` | 1,458 | 7 | 1 | 0 |
| 8,000 | `sleep` | 309 | 11 | 0 | 0 |

The one lag pass was native to native in block 3. Its median lag was
4.753 µs against 53.113 µs median completion, but 60 of 4,096 offers
were rejected. In each slow-peer control, 128 of 256 offers succeeded
and the other 128 were rejected. Each exited with status 1 as expected.

**The driver also missed offers without a peer.** At 2,000/s, all six
ready-task runs in blocks 2 and 3 rejected work. Maximum scheduling
lag reached 26–48 ms. All nine 8,000/s controls completed every task.
The four-CPU cgroup reported no additional throttling. The 2,000/s
schedule also spans four times as long, about 2.048 s versus 0.512 s.

## Does the schedule length explain the misses?

We ran a separate [16-run control](windows.json.gz) on the unmodified
[`load-control`](../../../rpc-bench/README.md#is-the-generator-late-before-doing-any-rpc-work)
binary. The [controller](windows.py) rotated four settings through every
position and balanced which setting came next. Nominal window means
task count divided by rate. The first task is due immediately, so the
last is due one interval before the end of that window.

| Nominal window | Tasks/s | Tasks per run | Rejections by block | Maximum lag range |
| ---: | ---: | ---: | ---: | ---: |
| 512 ms | 2,000 | 1,024 | 0, 0, 0, 0 | 1.62–12.92 ms |
| 512 ms | 8,000 | 4,096 | 0, 0, 409, 0 | 2.00–89.59 ms |
| 2,048 ms | 2,000 | 4,096 | 0, 0, 0, 28 | 2.09–31.67 ms |
| 2,048 ms | 8,000 | 16,384 | 0, 0, 0, 3 | 2.39–6.97 ms |

Thirteen runs admitted every task. One short run accounted for 409 of
the 440 rejections. Misses occurred at both rates and both lengths.
The cgroup recorded no additional throttling. These results cannot tell
us how much delay came before the permit check or after admission.

Next, use the [bounded offer recorder](../../../rpc-bench/src/load/offers.rs)
in a scratch ready-task run. Compare late offers with delays before the
first task poll and keep untraced controls. Confirm generator headroom
on isolated cores before ranking endpoints. Allocations, other RPC
shapes, TLS and dedicated-host qualification remain open.

## What changes between runs?

The [previous trial](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-driver-pacing/README.md) cut median scheduling
lag at a cost in CPU. We used three scratch builds at
[`5a3e543`](https://github.com/mingley/pure-protobuf/commit/5a3e54319af0f93b12c2785544e30ed358b71598).

| Build | How the client waits for an offer that is still in the future |
| --- | --- |
| `base` | The current [Tokio timer](../../../rpc-bench/src/load.rs) |
| `spin` | The [SB-27j driver](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-driver-pacing/driver.patch) yields, sleeps until 60 µs before the due time if possible, then spins until due |
| `sleep` | The [same driver without spinning](sleep.patch) yields and sleeps for the full remaining time |

The two experimental waits run only on the root future of a multithreaded
runtime at constant periods from 100 µs to 1 ms. Each targets the original
schedule. A late offer still uses its original timestamp. Sleep can
overshoot, changing which tasks run together. The difference between
`sleep` and `spin` includes those effects.

### Matched calls and controls

[Capture](wakes.py) reuses the [earlier workloads](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-driver-pacing/sweep.py).
Each block has two rates, a ready task without network I/O and four RPC
pairings at each rate. The native and Tonic clients each call both servers.
Every server uses the `base` executable. Each RPC returns four replies on
one plaintext connection using Prost, identity compression and 1,024-byte
seeded payloads in each direction with full validation. The response
channel has eight slots. RPC clients warm up with 32 verified calls.

There are 4,096 scheduled offers per run, 32 permits and a 15-second
ceiling. Block two reverses the workload order of block one. Block three
alternates the rates. For each workload every build goes first, second
and third once. The six possible orders each occur five times overall.
This balances position. Within one workload any two builds still run in
one order twice and the other order once.

Six additional runs use a Tonic server with a 10 ms reply gap and
256 offers at 2,000/s. They test the rejection path only.
The schedule [probe](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-schedule-window-20261213/probe.py) checks
constant, traced, Poisson, count-limited, slow and incomplete schedules.
The scratch driver tests check exact offsets, cancellation with a pending
call and fallback on workers and a single-thread runtime.

### Reading the counters

The driver and server each get two Tokio workers, pinned with their
process to CPU 1 and CPU 4 respectively. The cores are distinct but
shared. A single Python controller runs one client at a time. It samples
[reaped child usage](https://docs.python.org/3/library/resource.html#resource.RUSAGE_CHILDREN)
before starting, after the client exits with the server still running, and
after stopping and waiting for the server. Differences give whole-process
user and system CPU and [Linux context switches](https://man7.org/linux/man-pages/man2/getrusage.2.html).
This includes setup, warmup, scheduling, reporting and teardown. Server
cost covers its lifetime until termination. Context switches cannot
identify a specific timer, count executor wakes or isolate spin time.

Lag covers all scheduled offers, including rejected ones. Completion
latency runs from scheduled arrival through validation and final status
for admitted calls. The report counts rejections separately and the client
exits with status 1 if any occur. Only successes contribute to served/s.
The [workload check](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/rx-10d/README.md) requires at least 99% served,
no RPC errors or timeouts and completion p99 at most 5 ms. We also check
whether median scheduling lag is within 10% of median completion.
Passing that screen alone cannot establish
[generator headroom](../../benchmark-contract.md#41-coordinated-omission-prevention).

## Replay without a build

Use Python 3.12 from the repository root. [Results](results.py) checks
the [archive](cells.json.gz) against the build and source hashes, order,
per-process totals, outcomes and latency populations. The default CSV
includes every run. `--matched` prints median paired changes in CPU
and switches using only equal admission within one block, rate and pairing.
Blank deltas indicate an unavailable comparison. Control rates are tasks
per second.

```sh
study=docs/evidence/grpc-driver-wakes
python3 -B "$study/test_results.py"
python3 -B "$study/results.py"
python3 -B "$study/results.py" --matched
python3 -B "$study/windows.py"
```

## Repeat on Linux

Use Rust 1.100.0, protoc 35.1, Linux CPUs 1 and 4 on separate cores and
no preload hooks. The lockfile pins Tonic 0.14.6 and Tokio 1.53.1. Run in
Bash. The commands keep patches and binaries in a temporary tree. The
[earlier test fix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-driver-pacing/test-samples.patch) applies
only to test code. The experiment leaves the shipping driver unchanged.

```bash
set -eo pipefail
study="$PWD/docs/evidence/grpc-driver-wakes"
prior="$study/../grpc-driver-pacing"
work=$(mktemp -d)
echo "$work"
git clone --quiet --shared --no-checkout . "$work/src"
git -C "$work/src" sparse-checkout set --no-cone '/*' '!/docs/evidence/'
git -C "$work/src" checkout --quiet --detach 5a3e54319af0f93b12c2785544e30ed358b71598
export CARGO_TARGET_DIR="$work/build" CARGO_INCREMENTAL=0
manifest="$work/src/rpc-bench/Cargo.toml"
for arm in base spin sleep
do
  if [ "$arm" = spin ]
  then
    git -C "$work/src" apply "$prior/driver.patch"
    git -C "$work/src" apply "$prior/test-samples.patch"
  elif [ "$arm" = sleep ]
  then
    git -C "$work/src" apply "$study/sleep.patch"
  fi
  cargo build --locked --release --manifest-path "$manifest" --bin rpc-bench
  cp "$work/build/release/rpc-bench" "$work/$arm"
done
for arm in base spin sleep
do
  TOKIO_WORKER_THREADS=2 python3 -B "$study/../grpc-schedule-window-20261213/probe.py" "$work/$arm"
done
python3 -B "$study/wakes.py" "$work" "$work/cells.json.gz"
python3 -B "$study/results.py" --input "$work/cells.json.gz" --bin-dir "$work"
python3 -B "$study/results.py" --input "$work/cells.json.gz" --bin-dir "$work" --matched
python3 -B "$study/windows.py" --capture --input "$work/windows.json.gz" --bin-dir "$work"
for arm in sleep spin base
do
  cargo fmt --manifest-path "$manifest" -- --check
  cargo test --locked --manifest-path "$manifest" --bin rpc-bench --test worker \
    --test fairness --test tonic_fairness --test load_shapes
  cargo clippy --locked --manifest-path "$manifest" --bin rpc-bench --tests -- -D warnings
  if [ "$arm" = sleep ]
  then
    git -C "$work/src" apply --reverse "$study/sleep.patch"
  elif [ "$arm" = spin ]
  then
    git -C "$work/src" apply --reverse "$prior/test-samples.patch"
    git -C "$work/src" apply --reverse "$prior/driver.patch"
  fi
done
git -C "$work/src" diff --exit-code
```
