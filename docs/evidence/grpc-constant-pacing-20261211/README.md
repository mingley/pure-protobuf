# A separate timer reduced bursts but missed the gRPC latency budget

**Decision · SB-27d · dev-loop · December 11, 2026.** Keep the current load generator. The [trial patch](candidate.patch) gives one blocking worker the job of waiting for absolute deadlines. It reduced rejected offers at 32,000/s from 8,154 to 393 across both clients and both blocks. At 2,000/s **all four paired completion p99s got worse**, rejected offers rose from 116 to 198 and each client spent more CPU per successful RPC.

Neither generator qualified for a transport comparison. Even median scheduling lag consumed 24–44% of median completion latency with the worker and 39–84% with the original timer. The [benchmark contract](../../benchmark-contract.md#41-coordinated-omission-prevention) sets a 10% ceiling. Neither the library nor the shipping benchmark changed. The experimental `--pacing=thread` flag exists only in the patch.

[Replay all cells](#replay) · [Why count pending starts?](../grpc-offer-trace-20261211/README.md) · [Endpoint targets](../../scoreboard.md#grpc-client-and-server)

## Timing on a fixed Tonic server

The [timing capture](timing.json.gz) used no tracing or CPU hooks. Read each pair as **block 1 / block 2**. Each block scheduled 4,096 offers per row. The second reversed rate order, client order within each rate, and timer order within each client pair. Completion percentiles cover successful RPCs from scheduled arrival. Scheduling lag covers all offers, including rejected ones. The replay also prints first-reply percentiles, lag p99 and elapsed-time throughput.

| Offers/s | Client | Timer | Rejected | Completed/s | Start lag p50 (µs) | End p50 (µs) | End p99 (ms) | Lag/end p50 (%) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | Native | stock | 48 / 48 | 1,976 / 1,976 | 623 / 679 | 781 / 812 | 20.56 / 2.78 | 79.8 / 83.6 |
| 2,000 | Native | thread | 73 / 0 | 1,965 / 2,000 | 83 / 83 | 192 / 189 | 21.16 / 4.73 | 43.4 / 44.1 |
| 2,000 | Tonic | stock | 0 / 20 | 1,999 / 1,990 | 583 / 787 | 739 / 938 | 1.59 / 14.19 | 78.9 / 84.0 |
| 2,000 | Tonic | thread | 75 / 50 | 1,964 / 1,976 | 86 / 85 | 214 / 210 | 23.23 / 20.96 | 40.3 / 40.4 |
| 32,000 | Native | stock | 1,572 / 1,794 | 19,617 / 17,883 | 707 / 732 | 1,585 / 1,724 | 2.30 / 3.09 | 44.6 / 42.4 |
| 32,000 | Native | thread | 33 / 315 | 31,719 / 29,511 | 62 / 81 | 165 / 250 | 1.12 / 1.96 | 37.5 / 32.4 |
| 32,000 | Tonic | stock | 3,075 / 1,713 | 7,906 / 18,425 | 1,467 / 730 | 2,022 / 1,864 | 25.79 / 2.83 | 72.6 / 39.1 |
| 32,000 | Tonic | thread | 38 / 7 | 31,513 / 31,893 | 88 / 91 | 366 / 378 | 1.23 / 0.98 | 24.0 / 24.0 |

A lower median delay made the new timer look attractive at 2,000/s. The Tonic client's first block shows the risk of using that metric alone. Its median completion fell from 739 to 214 µs while p99 rose from 1.59 to 23.23 ms. Both timers produced large outliers on this shared host.

## Where the CPU and offers went

The CPU and trace columns below come from **two more sweeps**. CPU time is per covered successful completion. Core usage is a percentage of one logical CPU. Gaps are intervals between actual offers. The last column counts rejections whose pre-check timestamp preceded all 32 outstanding task starts. See the [trace definitions and cancellation controls](../grpc-offer-trace-20261211/README.md#read-a-rejection).

| Offers/s | Client | Timer | Client µs/RPC | Server µs/RPC | Client core (%) | Median gap (µs) | Gap p99 (µs) | 32 pending |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | Native | stock | 46.43 / 58.66 | 38.71 / 50.31 | 9.2 / 11.7 | 34.36 / 30.93 | 1,320.7 / 1,335.0 | 0 / 14 |
| 2,000 | Native | thread | 69.39 / 81.51 | 50.73 / 51.24 | 13.9 / 16.3 | 499.93 / 499.88 | 546.1 / 538.9 | 0 / 4 |
| 2,000 | Tonic | stock | 60.50 / 71.86 | 41.78 / 46.23 | 12.1 / 14.3 | 5.06 / 43.81 | 2,305.3 / 1,376.1 | 0 / 4 |
| 2,000 | Tonic | thread | 98.73 / 95.61 | 57.63 / 56.84 | 19.7 / 19.1 | 499.93 / 499.92 | 531.4 / 565.5 | 0 / 0 |
| 32,000 | Native | stock | 26.85 / 26.78 | 25.03 / 24.87 | 47.9 / 46.3 | 0.46 / 0.46 | 1,753.0 / 1,692.6 | 588 / 1,018 |
| 32,000 | Native | thread | 29.44 / 30.22 | 27.26 / 27.11 | 89.8 / 92.5 | 2.42 / 2.52 | 141.6 / 129.8 | 0 / 0 |
| 32,000 | Tonic | stock | 58.56 / 35.47 | 50.67 / 27.91 | 60.2 / 66.9 | 0.66 / 0.67 | 1,019.3 / 1,557.3 | 837 / 953 |
| 32,000 | Tonic | thread | 34.67 / 38.26 | 27.71 / 28.34 | 99.7 / 99.5 | 1.21 / 1.29 | 312.7 / 226.7 | 0 / 0 |

- At 2,000/s the worker brought median inter-arrival time close to the intended 500 µs. It increased client CPU per covered completion by 33–63% in the four paired CPU cells.
- At 32,000/s the intended interval was 31.25 µs. With the worker, the median still fell below 3 µs in all four traced cells. Rejections with 32 pending starts fell from 3,396 to zero. The separate CPU sweep showed the Tonic client at 99.7% and 99.5% of its core. This leaves little room for other work.
- The slow-service trace retained 1,024 offers per cell at 2,000/s and three 10 ms reply gaps. At least 60 slots would be needed to keep up. Across the four cells per timer, the original rejected 2,183 offers and the worker rejected 2,214. There were zero and 17 rejections with 32 pending starts, respectively. More precise scheduling cannot compensate for this service limit.
- All 56 cells retained every scheduled offer. There were no RPC failures, timeouts or unfinished calls. Every run with a local rejection exited nonzero after saving the report. Admission differed between timing, CPU and trace runs. Never divide counts across sweeps.

[CPU captures](cpu.json.gz) use the [existing client-side socket observer](../grpc-four-reply-offered-load-20261207/wire_cpu.c). It samples both process clocks at the final warmup trailer and every 128 measured trailers, including the timer worker in client CPU. The last incomplete interval is excluded. Calls may straddle the window and final decoding follows socket receipt. [Traces](trace.json.gz) capture the complete admission sequence separately. Allocation and instruction counts were outside this pacing experiment.

## Implementation and controls

Both clients used the same Tonic server binary on CPU 4. The full client process, including the optional worker, ran on CPU 1. The host exposed distinct core IDs, Linux x86_64, a four-CPU cgroup quota and no observed throttling. Both processes used two Tokio workers each. One warmed connection carried a 1 KiB deterministic request and four fully checked 1 KiB replies, with the same Prost 0.14.4 codec, Tonic 0.14.6 peer, 32 warmups, 32 permits and response channel depth eight. The client timeout was five seconds.

The stock path waits with Tokio 1.53.1 timers. The candidate has one outstanding deadline at a time. It waits off the RPC executor using a bounded channel and an interruptible receive timeout. Dropping the sender interrupts a long wait. The normal admission loop still processes overdue offers using their original due times. Both binaries ran the delayed-generator control, and the patch tests cancellation and preservation of all scheduled offsets.

## Replay

From the repository root, these commands validate the archived results without starting a workload. The [validator](summarize.py) checks binary and driver identities, ordering, timer selection, full response work, trace and CPU populations, and all exit codes. The [negative controls](test_summary.py) reject mixed, missing or duplicated cells.

```sh
study=docs/evidence/grpc-constant-pacing-20261211
python3 -B "$study/test_summary.py"
python3 -B "$study/summarize.py"
```

## Rebuild the experiment

Use glibc Linux with CPUs 1 and 4 on separate cores. The original run used Rust 1.100.0, protoc 35.1, GCC 14.2 and Python 3.12. The stock executable was built at [300b61a](https://github.com/mingley/pure-protobuf/commit/300b61acaa6b7f896a9effa9ffc6eab8be04fab4). The benchmark sources and tests were identical at [4825d6f](https://github.com/mingley/pure-protobuf/commit/4825d6ff7e22c2fc5d251a977817b31a979976a0), the patch base. Rebuild both arms in an isolated directory. Supply `--bin-dir` to validate local digests. Do not compare an instrumented run with a bare run.

```sh
set -e
study="$PWD/docs/evidence/grpc-constant-pacing-20261211"
work=$(mktemp -d)
mkdir "$work/src"
git archive 4825d6ff7e22c2fc5d251a977817b31a979976a0 | tar -x -C "$work/src"
manifest="$work/src/rpc-bench/Cargo.toml"
for arm in stock thread; do
  if [ "$arm" = thread ]; then
    (cd "$work/src" && git apply "$study/candidate.patch")
  fi
  cargo test --locked --manifest-path "$manifest" --target-dir "$work/build" \
    --bin rpc-bench --test worker --test fairness --test load_shapes --test tonic_fairness
  cargo build --release --locked --manifest-path "$manifest" --target-dir "$work/build" --bin rpc-bench
  cp "$work/build/release/rpc-bench" "$work/$arm"
done
cc -Wall -Wextra -Werror -O2 -fPIC -shared \
  "$study/../grpc-four-reply-offered-load-20261207/wire_cpu.c" -o "$work/wire_cpu.so"
python3 -B "$study/sweep.py" --bin-dir "$work" --out "$work/results"
python3 -B "$study/summarize.py" --bin-dir "$work" --results "$work/results"
```

For the next endpoint comparison, establish independent generator headroom under SB-22 before claiming throughput or latency ratios. For work on the runtime itself, RX-10 can build on the [per-side task spawn counts](../rx-10a/README.md) to measure handoffs and wakes separately from generator activity.
