# Can the load driver wait more precisely without spending more CPU?

**SB-27j · December 13, 2026 · dev-loop** · [Replay the results](#replay-the-results)
· [Run the control](../../../rpc-bench/README.md#is-the-generator-late-before-doing-any-rpc-work)

**Keep the current timer.** Waiting on the driver brought down median
scheduling lag in all 16 paired RPC comparisons. Whole-client CPU rose
**33–96%**. Even in the six pairs where both builds completed all 4,096
offers, the increase was **49–96%**. Completion p99 got worse in four
pairs, including three at the lower rate. This extends the
[ready-task baseline](../grpc-generator-control/README.md) and the
[separate timer worker trial](../grpc-constant-pacing-20261211/README.md).

## Can we compare the transports yet?

No. The [generator limit](../../benchmark-contract.md#41-coordinated-omission-prevention)
is 10% of completion p50. Median scheduling lag alone exceeded that
limit in all 16 base runs and 15 of 16 trial runs. The one exception,
native to native at 8,000/s in block 1, had 5.139 µs median lag against
52.969 µs median completion (9.70%). But lag p99 reached 237.248 µs
and **51 offers were rejected**. Only 98.75% completed.

Every table shows **base / trial** in each paired cell. The [workload
budget](../rx-10d/README.md) separately requires at least 99% of offers
served, no RPC failures or timeouts and completion p99 at most 5 ms.
No run met both the median lag screen and that budget. Every admitted
call succeeded. Rejections stayed visible in the report and exit code.

| Offered/s | Lag p50 as % of completion p50 | Rejected of 32,768 per arm | Runs within workload budget | Higher trial completion p99 |
| ---: | ---: | ---: | ---: | ---: |
| 2,000 | 80.94–86.56 / 17.03–21.20 | 15 / 106 | 5 / 4 of 8 | 3 of 8 |
| 8,000 | 66.49–83.02 / 9.70–19.98 | 1,057 / 382 | 5 / 6 of 8 | 1 of 8 |

Holding the peer fixed matters. For example, Tonic to Tonic at 8,000/s
went from 383 rejected offers to zero in block 1, then from zero to
331 in block 2. Neither order establishes capacity. The data cannot
support a speed ratio for either endpoint.

## How much does pacing alone cost?

All immediately ready tasks completed without any RPC work. At 8,000/s
the trial reduced median lag from over four arrival slots to under 4 µs,
while CPU rose from about 23 to 83 ms per 4,096 tasks.

| Offered/s | Block | Rejected | Lag p50 (µs) | Lag p99 (µs) | Client CPU (ms) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 1 | 0 / 0 | 653.9 / 14.4 | 1,783.4 / 226.7 | 63.17 / 105.85 |
| 8,000 | 1 | 0 / 0 | 572.2 / 3.6 | 1,758.1 / 28.9 | 22.36 / 82.14 |
| 8,000 | 2 | 0 / 0 | 593.7 / 3.8 | 1,927.9 / 174.3 | 23.53 / 83.05 |
| 2,000 | 2 | 0 / 0 | 704.9 / 14.1 | 1,922.2 / 144.8 | 63.76 / 88.02 |

## Four-reply comparisons

Each row matches two runs with the same client and server transport.
Latency is in µs, CPU in ms per run. CPU includes every offered call,
even when the number admitted differs. The [replay](replay.py) also prints
the server CPU for each run.

| Offered/s | Block | Client → server | Rejected | Successful/s | Lag p50 | Lag p99 | End p50 | End p99 | Client CPU |
| ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 1 | Native → Native | 0 / 0 | 1999.4 / 2000.0 | 752.1 / 22.8 | 1,894.4 / 2,473.3 | 885.8 / 108.2 | 2,079.2 / 7,620.4 | 243.14 / 363.04 |
| 2,000 | 1 | Tonic → Native | 0 / 22 | 2000.2 / 1989.6 | 641.1 / 27.1 | 1,700.2 / 1,606.6 | 750.4 / 131.4 | 1,864.0 / 4,758.7 | 280.29 / 466.73 |
| 2,000 | 1 | Tonic → Tonic | 0 / 14 | 1999.4 / 1993.5 | 757.4 / 25.5 | 2,081.7 / 2,629.9 | 912.0 / 137.6 | 5,178.1 / 6,177.1 | 285.47 / 410.79 |
| 2,000 | 1 | Native → Tonic | 0 / 13 | 1999.2 / 1994.0 | 721.1 / 23.0 | 1,945.1 / 2,841.6 | 833.1 / 134.5 | 2,310.7 / 1,252.1 | 191.25 / 305.54 |
| 8,000 | 1 | Native → Native | 270 / 51 | 7469.9 / 7901.2 | 741.4 / 5.1 | 32,070.5 / 237.2 | 893.1 / 53.0 | 2,023.4 / 1,992.9 | 119.61 / 221.77 |
| 8,000 | 1 | Tonic → Native | 0 / 0 | 7986.2 / 8000.9 | 725.0 / 15.5 | 1,573.2 / 442.9 | 1,040.8 / 84.6 | 1,884.3 / 1,140.8 | 173.98 / 341.22 |
| 8,000 | 1 | Tonic → Tonic | 383 / 0 | 7241.2 / 7970.7 | 792.1 / 15.1 | 14,193.6 / 192.4 | 1,040.0 / 81.1 | 23,438.8 / 1,255.6 | 156.32 / 292.46 |
| 8,000 | 1 | Native → Tonic | 3 / 0 | 7975.2 / 7999.6 | 728.3 / 12.2 | 1,826.2 / 100.1 | 1,095.3 / 61.2 | 3,257.7 / 325.0 | 165.35 / 237.03 |
| 8,000 | 2 | Native → Tonic | 0 / 0 | 7982.9 / 8000.8 | 701.7 / 11.2 | 1,470.8 / 69.6 | 920.1 / 57.9 | 1,772.4 / 234.9 | 119.47 / 221.21 |
| 8,000 | 2 | Tonic → Tonic | 0 / 331 | 7998.1 / 7354.3 | 711.8 / 15.1 | 1,565.1 / 13,590.4 | 1,026.5 / 82.1 | 1,888.6 / 22,158.0 | 157.63 / 277.76 |
| 8,000 | 2 | Tonic → Native | 0 / 0 | 7994.8 / 8000.6 | 708.2 / 14.9 | 1,604.8 / 135.5 | 1,049.5 / 76.6 | 1,936.2 / 309.0 | 170.74 / 311.95 |
| 8,000 | 2 | Native → Native | 401 / 0 | 7137.1 / 8001.2 | 814.4 / 7.1 | 15,375.0 / 140.3 | 992.4 / 53.5 | 28,266.1 / 406.6 | 144.54 / 224.89 |
| 2,000 | 2 | Native → Tonic | 11 / 15 | 1994.1 / 1993.0 | 627.1 / 25.5 | 5,596.0 / 8,989.9 | 768.0 / 138.4 | 10,522.7 / 10,226.5 | 240.79 / 321.04 |
| 2,000 | 2 | Tonic → Tonic | 4 / 42 | 1989.9 / 1979.8 | 724.8 / 25.3 | 8,733.4 / 15,211.2 | 895.4 / 148.4 | 11,459.0 / 2,700.6 | 278.33 / 388.80 |
| 2,000 | 2 | Tonic → Native | 0 / 0 | 1998.6 / 2000.4 | 794.0 / 26.8 | 2,026.0 / 161.1 | 923.5 / 126.2 | 2,207.2 / 595.8 | 236.22 / 397.42 |
| 2,000 | 2 | Native → Native | 0 / 0 | 2000.1 / 2000.4 | 606.2 / 20.4 | 1,186.0 / 53.1 | 714.7 / 100.6 | 1,348.6 / 229.6 | 203.37 / 321.09 |

For the slow control, the Tonic server delayed successive replies by
10 ms. Both clients rejected 128 of 256 offers with both builds. All four
commands exited with status 1 and retained the results.

| Offered/s | Block | Client → server | Rejected | Successful/s | Lag p50 | Lag p99 | End p50 | End p99 | Client CPU |
| ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 3 | Tonic → Tonic | 128 / 128 | 805.7 / 836.8 | 665.2 / 19.5 | 1,737.6 / 86.4 | 34,151.8 / 33,187.3 | 36,340.9 / 35,304.3 | 43.81 / 36.48 |
| 2,000 | 3 | Native → Tonic | 128 / 128 | 818.4 / 842.8 | 786.3 / 24.5 | 1,985.1 / 112.3 | 34,267.8 / 33,154.7 | 36,738.6 / 34,375.7 | 22.85 / 28.26 |

## What changed

The [experiment patch](driver.patch) applies only to a scratch checkout.
The regular driver [waits on a Tokio timer](../../../rpc-bench/src/load.rs).
The trial uses the calling thread of the multi-thread runtime for constant
arrivals spaced 100–1,000 µs apart in `load` and `load-control`. When an
arrival is still in the future, it yields for cancellation, recomputes
the time remaining to the original deadline, sleeps until the last
60 µs and spins for any remaining time. A late wake can still miss the
deadline. Overdue arrivals follow the existing catch-up path. This tests
the whole wait strategy together.

A wait can delay cancellation until the thread wakes. WorkerService,
spawned tasks, current-thread runtimes, Poisson arrivals and closed-loop
calls keep the original behavior. The patch tests the selection, scheduled
offsets and cancellation with a pending call. The [schedule probe](../grpc-schedule-window-20261213/probe.py)
also exercises both builds with traced, untraced, Poisson, count-limited,
slow-server and incomplete schedules.

The capture pins the original patch byte for byte. Clippy flagged a
synchronous mutex in its offset test. Apply the [test-only correction](test-samples.patch)
after building the release binary. It collects the eight timestamps on
a bounded channel and changes only the `#[cfg(test)]` module.

### How the runs match

The [sweep](sweep.py) reuses the [untraced workload](../grpc-generator-control/measure.py).
Each pair changes only the client binary. Both arms use the base server
executable, even when Tonic is the client. The second block reverses
the rates, workloads and arm order. Each normal run schedules 4,096
offers with 32 permits and a 15 s ceiling. The first offer is due at
zero. A ready-task control exercises the same generator without sockets.

One plaintext connection carries 32 verified warmups and then one 1 KiB
request and four 1 KiB replies per RPC. Both transports use Prost 0.14.4,
identity compression, full payload checks with seed 7, a spawned producer
and queue depth eight. Runs record first replies without offer traces.
End latency runs from the scheduled send through the last verified reply.
Successful RPCs/s divides successes by elapsed time through drain. The lag distribution includes
rejected offers. The completion distribution contains admitted calls.

Linux pinned each entire client to logical CPU 1 and each server to CPU 4,
with two Tokio workers per process. These are distinct core IDs on a
shared x86-64 host with a four-CPU quota. CPU is whole-process user plus
system time, including `taskset`, setup, warmup, pacing, reporting and
teardown. The harness reads `RUSAGE_CHILDREN` after reaping the client
and then after terminating and reaping the peer. The peer total covers its
lifetime until termination. This measurement cannot isolate RPC work or
attribute CPU differences to a single function.

## Replay the results

At the repository root with Python 3.12, verify the [44 saved reports](cells.json.gz)
without starting a server. [Replay](replay.py) checks build and driver
hashes, both orders, schedule coverage, populations, payload checks,
throughput, exit codes and CPU accounting. It prints both process CPU
totals in ms and latency in ns. The control rate is tasks/s.

```sh
study=docs/evidence/grpc-driver-pacing
python3 -B "$study/test_replay.py"
python3 -B "$study/replay.py"
```

### Repeat on Linux

Use the study scripts from this checkout. Build both arms in the same
directory at [69bfdc6](https://github.com/mingley/pure-protobuf/commit/69bfdc618ecc3d244db9b863f011975604465076).
The capture used Rust 1.100.0, protoc 35.1, Tokio 1.53.1 and Tonic 0.14.6.
Use CPUs 1 and 4 on separate cores without preload hooks. The local binary
hashes can differ from the archive, so pass `--bin-dir` for fresh results.

```sh
set -e
study="$PWD/docs/evidence/grpc-driver-pacing"
work=$(mktemp -d)
git clone --quiet --shared --no-checkout . "$work/src"
git -C "$work/src" sparse-checkout set --no-cone '/*' '!/docs/evidence/'
git -C "$work/src" checkout --quiet --detach 69bfdc618ecc3d244db9b863f011975604465076
manifest="$work/src/rpc-bench/Cargo.toml"
for arm in base candidate; do
  if [ "$arm" = candidate ]; then
    git -C "$work/src" apply "$study/driver.patch"
  fi
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$work/build" --bin rpc-bench
  cp "$work/build/release/rpc-bench" "$work/$arm"
  if [ "$arm" = candidate ]; then
    git -C "$work/src" apply "$study/test-samples.patch"
  fi
  cargo clippy --locked --manifest-path "$manifest" --target-dir "$work/build" \
    --bin rpc-bench --tests -- -D warnings
  cargo test --locked --manifest-path "$manifest" --target-dir "$work/build" \
    --bin rpc-bench --test worker --test fairness --test tonic_fairness --test load_shapes
  TOKIO_WORKER_THREADS=2 python3 -B "$study/../grpc-schedule-window-20261213/probe.py" "$work/$arm"
done
python3 -B "$study/sweep.py" "$work" "$work/cells.json.gz"
python3 -B "$study/replay.py" --input "$work/cells.json.gz" --bin-dir "$work"
```

## Next experiment

Under RX-10, [SB-27k](../../plan/world-class/tasks.json) separates the cost
of spinning from waking up more often.
Add a sleep-only arm to the same paired schedule. Record voluntary and
involuntary context switches with CPU time for each process. Compare CPU
at equal admissions and report every unmatched run. Keep the slow control.
The cgroup recorded no throttling during this sweep, but affinity did
not reserve cores. Isolated generator headroom, allocation counts, TLS,
other call shapes and independent-host qualification remain open.
