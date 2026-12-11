# Which client keeps up with four replies per RPC?

**Dev-loop result, December 11, 2026 · SB-27b.** With a fixed Tonic server, the native client served **99.19% and 99.68%** of 16,000 offered RPCs/s. Tonic served **97.58% and 93.02%**. Native met the admission and latency budget in both blocks at 8,000 and 16,000/s. Both clients missed admission at 32,000/s.

There is **no measured 3× win**. At 2,000/s in the first block Tonic had the lower completion p99. In the second block both clients missed the 5 ms budget even at that low rate. Generator lag reached about 16 ms at p99. Neither these short runs nor a count of passing rates gives a sustainable capacity ratio.

[Replay the results](#replay-or-rebuild) · [Swap servers instead](../grpc-four-reply-offered-load-20261207/README.md) · [Project targets](../../scoreboard.md#current-standing)

## What changed between runs?

Only the client transport switched within each pair. A fresh Tonic 0.14.6 server ran in a separate process per cell. Both clients and the server came from the same release binary and used Prost 0.14.4, identity compression and plaintext loopback TCP. This compares the client stacks including the load generator, serialization and full-body checks. It does not compare protobuf codecs or isolate the HTTP/2 backend.

Each RPC sent 1,024 bytes and received four 1,024-byte replies. Both ends checked the deterministic noise payloads (seed 7). Each process used two Tokio workers, pinned to one logical CPU per process, client on 1 and server on 4. The client used one connection, up to 32 active calls and a five-second per-RPC timeout. The archived commands included `--timeout-secs=2`, which the [load client at this revision](https://github.com/mingley/pure-protobuf/blob/7235370413afbfe8fbd53016c01dc84afe9aff19/rpc-bench/src/main.rs#L2440) ignored. No RPC timed out. The server response channel held eight messages.

After 32 sequential warmups, each rate had 4,096 constant-rate offers. The first block alternated which client ran first. The second reversed rate order and client order per rate. The [existing server study](../grpc-four-reply-offered-load-20261207/README.md#budget-and-admitted-throughput) supplied the budget. A pass requires at least 99% of offers served, zero RPC errors or timeouts, and completion p99 ≤5 ms from scheduled arrival. A separate paced control offered 128 calls at 200/s after eight warmups with three 10 ms gaps per RPC. The gaps alone exceed 5 ms, so this control checks early delivery only.

## Timing without instrumentation

Read paired values as **block 1 / block 2**. Lag, first response and end-to-end completion are in ms from scheduled arrival. Lag measures time until the task starts or the offer is rejected. First and end percentiles cover successful RPCs. At 16,000/s in block 2, Tonic's lag p99 exceeds its completion p99 because lag includes the 286 rejected offers.

| Offered/s | Client | Served | Successful/s | Lag p99 | First p50 | First p99 | End p50 | End p99 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2,000 | Native | 4096 / 4080 | 2000 / 1968 | 1.786 / 15.952 | 0.816 / 0.769 | 1.966 / 17.552 | 0.818 / 0.770 | 1.969 / 17.553 |
| 2,000 | Tonic | 4096 / 4044 | 2000 / 1974 | 1.271 / 16.400 | 0.778 / 0.793 | 1.419 / 19.309 | 0.779 / 0.795 | 1.422 / 19.313 |
| 8,000 | Native | 4096 / 4096 | 7979 / 7983 | 1.442 / 1.691 | 0.928 / 0.994 | 1.675 / 2.081 | 0.930 / 0.996 | 1.689 / 2.084 |
| 8,000 | Tonic | 4027 / 4083 | 7845 / 7954 | 1.823 / 1.732 | 1.125 / 1.013 | 6.208 / 2.263 | 1.127 / 1.015 | 6.413 / 2.265 |
| 16,000 | Native | 4063 / 4083 | 15825 / 15863 | 1.709 / 1.818 | 1.120 / 1.234 | 2.296 / 2.308 | 1.122 / 1.236 | 2.304 / 2.311 |
| 16,000 | Tonic | 3997 / 3810 | 15531 / 14826 | 1.970 / 10.119 | 1.389 / 1.368 | 2.693 / 3.869 | 1.396 / 1.371 | 2.740 / 3.896 |
| 32,000 | Native | 2477 / 2390 | 19155 / 18486 | 1.821 / 1.889 | 1.620 / 1.690 | 2.459 / 2.527 | 1.625 / 1.693 | 2.467 / 2.536 |
| 32,000 | Tonic | 2429 / 1913 | 18814 / 14098 | 2.010 / 2.011 | 1.805 / 1.803 | 2.735 / 24.919 | 1.807 / 1.804 | 2.753 / 25.121 |
| 200 | Native | 128 | 191 | 1.642 | 1.311 | 1.820 | 34.522 | 36.364 |
| 200 | Tonic | 128 | 191 | 1.237 | 0.943 | 1.441 | 34.239 | 36.080 |

All 58,036 admitted RPCs succeeded. The remaining 7,756 of 65,792 offers hit the local concurrency limit. These runs save their metrics and exit with failure on any rejection, even when the 99% budget holds. The replay checks exit codes, failure counts, both sample populations, and the elapsed time used for successful RPCs/s. [Timing data](timing.json.gz)

### Why older rates need a rerun

Through `c756df6`, the open-loop generator stopped the elapsed clock at the end of scheduling and counted calls completed later during drain. In a one-call release check with four warmups, 100 offers/s and 10 ms reply gaps, a 33.754 ms native call had a 0.009864 ms denominator. Tonic showed 40.111 ms against 0.147010 ms. [The fix](https://github.com/mingley/pure-protobuf/commit/7235370413afbfe8fbd53016c01dc84afe9aff19) waits for task completion within the drain deadline, settles cancellations and freezes elapsed time with the counters. Repeating the check gave 33.695 and 38.614 ms elapsed for 33.595 and 37.891 ms calls. The regression test below exercises all four native/Tonic pairings. This corrects the measurement only.

## CPU and allocations

Each column group came from a **separate sweep**. CPU is process µs per covered completion. Calls are successful allocation requests per covered completion. Bytes are requested bytes per covered completion. The Tonic server implementation remained fixed in all rows. At 16,000/s the native client's allocation count and bytes were lower in both blocks. The CPU gap narrowed to 0.57 µs in block 2. Server cost also varied.

| Offered/s | Client | Client µs | Server µs | Client calls | Client bytes | Server calls | Server bytes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 2,000 | Native | 48.51 / 47.09 | 41.72 / 39.37 | 17.15 / 17.16 | 12350.0 / 12081.4 | 42.19 / 42.20 | 30126.7 / 30118.5 |
| 2,000 | Tonic | 64.19 / 67.55 | 44.40 / 48.25 | 40.44 / 40.47 | 30737.7 / 30717.3 | 42.10 / 42.16 | 29777.8 / 30002.0 |
| 8,000 | Native | 26.91 / 32.26 | 24.93 / 29.52 | 17.41 / 17.43 | 12465.5 / 12304.0 | 42.24 / 42.26 | 30369.6 / 30407.9 |
| 8,000 | Tonic | 47.16 / 40.96 | 37.16 / 30.57 | 40.80 / 40.91 | 32257.4 / 32607.2 | 42.25 / 42.25 | 30415.7 / 30384.3 |
| 16,000 | Native | 23.07 / 30.21 | 22.71 / 29.14 | 17.74 / 17.95 | 12945.9 / 13108.3 | 42.31 / 42.28 | 30555.9 / 30535.2 |
| 16,000 | Tonic | 29.91 / 30.78 | 22.59 / 23.56 | 41.12 / 41.17 | 33260.9 / 33396.8 | 42.30 / 42.35 | 30538.2 / 30584.9 |
| 32,000 | Native | 23.12 / 22.42 | 22.07 / 22.05 | 18.64 / 18.92 | 13503.8 / 13286.3 | 42.47 / 42.32 | 30716.1 / 30584.4 |
| 32,000 | Tonic | 41.30 / 33.89 | 34.83 / 25.54 | 42.02 / 41.93 | 33484.5 / 33476.0 | 42.35 / 42.60 | 30613.2 / 30879.0 |
| 200 | Native | 144.73 | 237.83 | 16.56 | 11950.7 | 42.04 | 29458.4 |
| 200 | Tonic | 149.48 | 181.93 | 40.49 | 30105.4 | 42.15 | 29803.9 |

- [CPU data](cpu.json.gz) records process clocks at the client socket after the last warmup trailer and every 128 subsequent HTTP/2 trailers. Both endpoint clocks cover the same interval. The replay gives counts, per-core utilization and the exact successful population in each sweep. Up to 120 trailing successes fall outside the last full interval. In-flight work can cross either edge. Socket observation precedes final application decoding and the client clock includes scheduling and the observer. The selected descriptor's trailer count reconciled with successful calls including warmup. This check cannot rule out reconnects.
- [Client allocations](alloc-client.json.gz) and [server allocations](alloc-server.json.gz) use the same window rule and count one process at a time. The glibc hook covers successful `malloc`, `calloc` and `realloc`, charging the full requested size. Other allocation APIs, retained heap and peak memory remain unmeasured. Instrumentation can change admission. Never divide a counter by the timing sweep's successes.
- Linux 6.18.64 x86_64 reported AMD EPYC 9V74, five available CPUs, distinct core IDs and a four-CPU cgroup quota. No cell recorded cgroup throttling. There were up to two steal ticks per CPU per cell at 100 Hz. CPU windows reached 75.8% of one client core and 63.9% of one server core. These averages cannot establish spare capacity during late bursts.

## Replay or rebuild

From the repository root, use Python 3 to check all 72 archived cells without starting a server. The [validator](report.py) pins both binaries and the capture tools, requires both ordered blocks and the paced control, and checks exact arguments, payloads, allocation placement, counts and clock windows.

```sh
proof=docs/evidence/grpc-client-four-reply-20261211
python3 -B "$proof/test_report.py"
python3 -B "$proof/report.py"
```

To repeat the experiment on glibc Linux with CPUs 1 and 4 on separate cores, use the current [driver](../grpc-four-reply-offered-load-20261207/screen.py) with the measured source below. The original build used Rust 1.100.0, protoc 35.1, GCC 14.2.0 and Python 3.12.14. Both endpoints had SHA-256 `35dd0f307e650167e8ec4e5dcaa7a68d899e412baa1b02b47b9e8d89fec5d2b7`. A local rebuild may have a different digest. Supply the actual binary and hooks to verify the new captures.

```sh
set -e
proof=docs/evidence/grpc-client-four-reply-20261211
driver=docs/evidence/grpc-four-reply-offered-load-20261207
out=$(mktemp -d)
mkdir "$out/src"
git archive 7235370413afbfe8fbd53016c01dc84afe9aff19 | tar -x -C "$out/src"
manifest="$out/src/rpc-bench/Cargo.toml"
cargo test --locked --manifest-path "$manifest" --test load_shapes reply_gap_delivers
cargo build --locked --release --manifest-path "$manifest" --target-dir "$out/build" --bin rpc-bench
bin="$out/build/release/rpc-bench"
for name in wire_cpu allocation_count; do
  cc -Wall -Wextra -Werror -O2 -fPIC -shared "$driver/$name.c" -o "$out/$name.so"
done
for mode in timing cpu alloc-client alloc-server; do
  python3 -B "$driver/screen.py" --vary client --mode "$mode" --hooks "$out" \
    --client "$bin" --server "$bin" --out "$out/$mode.json.gz"
done
python3 -B "$proof/report.py" --results "$out" --binary "$bin" --hooks "$out"
```

## Next experiment

The [SB-27c follow-up](../grpc-offer-trace-20261211/README.md) records actual offer intervals, permit snapshots and task starts in separate diagnostic runs. SB-27d tests more precise pacing. The original timing data here cannot identify the cause of an individual rejection. For SB-22, use independent client and server hosts on x86_64 and arm64. Verify generator headroom, repeat each endpoint swap at matched load and at the common error and tail budget, and include TLS, other stream shapes, concurrency sweeps and confidence intervals under the [benchmark contract](../../benchmark-contract.md).
