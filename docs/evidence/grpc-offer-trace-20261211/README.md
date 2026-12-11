# Why did the gRPC load generator reject calls?

**Dev-loop diagnostic · SB-27c · December 11, 2026.** At 32,000 offers/s, **3,169 of 6,595 rejected offers** had 32 earlier admissions whose task starts were still pending at the pre-check timestamp. That pattern appeared **zero times in 2,176 rejections** with an intentionally slow server.

The harness can fill the concurrency window before those tasks begin the RPC. Tasks may start between the timestamp and the failed permit attempt. These overloads warrant a pacing experiment and cannot establish a client or server capacity ratio. For uninstrumented timings, see the [earlier client comparison](../grpc-client-four-reply-20261211/README.md).

## Read a rejection

1. The constant-rate generator computes a due time, waits if needed, and records the actual offer timestamp just before checking available permits. It tries to take one permit. The result determines whether the call was admitted. A concurrent release can change the permit count after the snapshot.
2. An admitted task records its start when first polled, before polling the RPC future. Its permit stays occupied until the task ends. A rejected offer never starts a task.
3. At each rejected offer, count earlier admissions whose start timestamp is **later** than the pre-check timestamp. Equal timestamps count as started. A count of 32 means the entire window was waiting for task starts at that observation. A count of zero leaves open where the started calls were spending time. This trace cannot distinguish transport, peer, executor or application work after task start.

For the 3,169 full-window cases, the oldest waiting admission and rejected offer were scheduled at least 1 ms apart. Their actual pre-check timestamps were at most 62.134 µs apart. This is direct evidence of catch-up. It does not explain every rejection or identify the cause of any particular late wakeup.

## All 12 cells

Each row covers one client and block. The three **waiting** columns partition rejections by the number of pending task starts. Intervals measure time between consecutive actual offers, including rejections. Max lag is the largest difference between offer time and due time. The ordinary scheduling-lag metric instead uses task start for admitted calls.

| Offered/s | Gap ms | Client, block | Served | Rejected | Waiting 0 | Waiting 1–31 | Waiting 32 | Interval p50 µs | Interval p99 µs | Max lag ms |
| ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 0 | Native 1 | 4,084 | 12 | 12 | 0 | 0 | 34.25 | 1,770.75 | 4.52 |
| 2,000 | 0 | Native 2 | 4,074 | 22 | 22 | 0 | 0 | 33.93 | 2,238.49 | 5.50 |
| 2,000 | 0 | Tonic 1 | 4,074 | 22 | 0 | 22 | 0 | 7.68 | 2,291.11 | 13.42 |
| 2,000 | 0 | Tonic 2 | 4,096 | 0 | 0 | 0 | 0 | 19.08 | 2,230.79 | 1.84 |
| 32,000 | 0 | Native 1 | 2,410 | 1,686 | 90 | 976 | 620 | 0.47 | 1,323.77 | 2.09 |
| 32,000 | 0 | Native 2 | 2,466 | 1,630 | 103 | 844 | 683 | 0.47 | 1,541.47 | 1.99 |
| 32,000 | 0 | Tonic 1 | 2,460 | 1,636 | 4 | 784 | 848 | 0.68 | 1,641.81 | 2.05 |
| 32,000 | 0 | Tonic 2 | 2,453 | 1,643 | 12 | 613 | 1,018 | 0.67 | 1,632.60 | 2.10 |
| 2,000 | 10 | Native 1 | 480 | 544 | 490 | 54 | 0 | 4.59 | 2,213.00 | 1.84 |
| 2,000 | 10 | Native 2 | 480 | 544 | 481 | 63 | 0 | 17.71 | 1,403.39 | 1.64 |
| 2,000 | 10 | Tonic 1 | 480 | 544 | 500 | 44 | 0 | 55.70 | 1,419.69 | 1.59 |
| 2,000 | 10 | Tonic 2 | 480 | 544 | 481 | 63 | 0 | 4.77 | 2,331.14 | 2.06 |

All 36,864 offers are present in [the raw capture](offers.json.gz). The 28,037 admitted calls all completed successfully. The other 8,827 failed local admission. No RPC timed out. The CLI saved reports and returned failure on every run with rejected calls.

- **Low rate.** At 2,000/s with no reply gap, 56 offers were rejected. None had all 32 starts pending. The earlier low-rate misses cannot be attributed to a specific cause from aggregate histograms.
- **Overload.** At 32,000/s the intended interval was 31.25 µs. Actual median intervals were under 1 µs on both clients and p99 exceeded 1 ms. Even the median scheduling lag exceeded 10% of median completion latency. These cells fail the [generator headroom rule](../../benchmark-contract.md#41-coordinated-omission-prevention).
- **Slow service.** A 10 ms delay between four replies imposes at least 30 ms per call. Sustaining 2,000/s requires at least 60 in flight, above the cap of 32. In 1,952 of 2,176 rejections all earlier admissions had already started.
- **Isolated generator delay.** A single-threaded unit test stalls the scheduler for 20 ms before its first permit check. Eight 1 ms arrivals are due. With one permit the first call is admitted, the next seven are rejected and the first task only starts afterward. Another test cancels an admitted call before it starts. This distinguishes a missing start from a rejected offer.

## Replay without running a workload

From the repo root, use the [validator](report.py) and its [controls](test_report.py). They check the pinned workload, both blocks, all scheduled offsets, start ordering, trace completeness, RPC counts, warmup and payload checks.

```sh
proof=docs/evidence/grpc-offer-trace-20261211
python3 -B "$proof/test_report.py"
python3 -B "$proof/report.py"
```

## Repeat on Linux

[Source 300b61a](https://github.com/mingley/pure-protobuf/commit/300b61acaa6b7f896a9effa9ffc6eab8be04fab4) used Rust 1.100.0, protoc 35.1, Tonic 0.14.6 and Prost 0.14.4. The local release binary SHA-256 was `5649381bf302eb5f8b3a7e68df15b6bb9b5ba154b60ce3d94c04461da4ee3449`. Both endpoints used that binary on one Linux x86_64 host with distinct core IDs, two Tokio workers per process, CPU 1 for the client and CPU 4 for the server. The cgroup quota was four CPUs. No CPU or allocator hooks were active.

The [driver](capture.py) reuses the pinned SB-27b schedule and arguments at 2,000 and 32,000/s. Each cell starts a fresh Tonic/Prost server and a client with one connection, 32 verified warmups, 32 permits, 1 KiB of deterministic request data and four 1 KiB replies verified in full. The response channel depth is eight. The client uses a five-second RPC timeout. The slow-service control keeps both client orders and reduces the count to 1,024 per run. Trace storage is sized to the measured count. All diagnostic timings include observation overhead.

```sh
set -e
proof=docs/evidence/grpc-offer-trace-20261211
out=$(mktemp -d)
mkdir "$out/src"
git archive 300b61acaa6b7f896a9effa9ffc6eab8be04fab4 | tar -x -C "$out/src"
manifest="$out/src/rpc-bench/Cargo.toml"
cargo test --locked --manifest-path "$manifest" --bin rpc-bench delayed_generator_catches_up
cargo test --locked --manifest-path "$manifest" --test load_shapes bounded_offer_trace
cargo build --release --locked --manifest-path "$manifest" --target-dir "$out/build" --bin rpc-bench
bin="$out/build/release/rpc-bench"
python3 -B "$proof/capture.py" --binary "$bin" --out "$out/offers.json.gz"
python3 -B "$proof/report.py" --binary "$bin" --input "$out/offers.json.gz"
```

## Follow-up

The [SB-27d pacing experiment](../grpc-constant-pacing-20261211/README.md) reduced overload rejections but increased low-rate p99 and client CPU in all four pairs. The candidate remains an archived patch. Neither timer passed the generator headroom check. SB-22 still needs independent hosts and repeated comparisons at the same error and latency budgets.
