# Matched native and Tonic gRPC endpoints over TCP

At [`bc4f20b`](https://github.com/mingley/pure-protobuf/commit/bc4f20bc9f31e64478f8383adec60897328fe3db), replacing only the Tonic server with the native server improved unary throughput by **1.50×** with a native client. On the same connection configuration, a server stream of four 1 KiB responses reached **0.80×** Tonic's throughput and took **1.88×** as long at p99. Every streaming block favored the Tonic server with this client. With the Tonic client fixed, the streaming throughput ratio ranged from 0.87× to 1.15×. This makes the short stream with the native client a concrete profiling target. A unary improvement alone would have missed it.

## Endpoint measurements

The load driver uses the same generated Prost 0.14.4 message types for all four pairings. Each timed cell completed 16,384 RPCs, with four blocks per cell. Columns show medians across blocks. Latency includes every response in an RPC. The 524,288 timed RPCs completed without errors, rejections or unfinished calls.

| RPC | Client | Server | RPC/s | p50 µs | p99 µs | Client CPU µs/RPC | Server CPU µs/RPC |
|---|---|---|---:|---:|---:|---:|---:|
| Unary | Native | Native | 83,690 | 81 | 264 | 15.3 | 7.0 |
| Unary | Native | Tonic | 56,086 | 123 | 381 | 19.5 | 19.8 |
| Unary | Tonic | Native | 54,592 | 131 | 426 | 25.9 | 8.9 |
| Unary | Tonic | Tonic | 44,873 | 159 | 442 | 28.1 | 23.5 |
| Server stream | Native | Native | 43,372 | 142 | 755 | 25.6 | 24.7 |
| Server stream | Native | Tonic | 53,685 | 130 | 393 | 21.7 | 22.3 |
| Server stream | Tonic | Native | 36,902 | 178 | 727 | 35.4 | 28.4 |
| Server stream | Tonic | Tonic | 36,367 | 185 | 695 | 34.2 | 30.5 |

For switching the server with the native client fixed, the four streaming throughput ratios ranged from 0.78× to 0.88× and p99 ratios from 1.72× to 2.12×. Ratios in the text are medians of within-block ratios. Dividing the two table medians can give a different result. Swapping the client with a Tonic server fixed gave the native client median throughput ratios of 1.19× for unary and 1.41× for streaming. [Timing samples](timing.json)

## Allocations per completed RPC

A separate counting-allocator build ran the same cells with 1,024 and 2,048
successful RPCs. Each estimate is the difference in process totals divided by
1,024, then the median across two blocks in opposite count order. Counts include
reallocations. Client totals include count-dependent reporting work. These are
requested allocations and bytes across each endpoint process.

| RPC | Client | Server | Client allocations | Server allocations | Client bytes | Server bytes |
|---|---|---|---:|---:|---:|---:|
| Unary | Native | Native | 10.4 | 10.7 | 11,533 | 13,803 |
| Unary | Native | Tonic | 12.0 | 37.2 | 11,671 | 26,019 |
| Unary | Tonic | Native | 36.9 | 18.2 | 26,791 | 14,420 |
| Unary | Tonic | Tonic | 36.8 | 37.2 | 26,646 | 25,935 |
| Server stream | Native | Native | 14.4 | 20.9 | 12,224 | 28,618 |
| Server stream | Native | Tonic | 19.3 | 45.2 | 14,952 | 31,865 |
| Server stream | Tonic | Native | 42.3 | 26.2 | 34,755 | 29,258 |
| Server stream | Tonic | Tonic | 42.3 | 45.2 | 34,734 | 31,873 |

With the native client fixed, the native server requested fewer allocations
than Tonic for the four-message stream while also taking longer at p99 in
the independent timing runs. [Allocation process totals](allocations.json)

## Smaller response batch reservation

[`65e44a4`](https://github.com/mingley/pure-protobuf/commit/65e44a4872940dbf874f1c88cdbebe3e385cb036)
sizes the native server's initial response vector to the application channel's
capacity, up to 64 slots. The measured service has eight slots. The drain can
still take a full burst. The client executable stayed pinned to `bc4f20b`
while the server rotated between the original native build, the changed
native build, and Tonic 0.14.6. All servers used the same Prost codec.

| Replies per RPC | Native server requested bytes/RPC, before → after | Native server allocations/RPC, before → after | Changed native / Tonic throughput | Changed native / Tonic p99 |
|---|---:|---:|---:|---:|
| Unary control | 13,331 → 13,762 | 10.68 → 10.64 | 1.52× | 0.68× |
| 4 | 28,501 → 25,065 | 20.14 → 20.12 | 0.94× | 1.32× |
| 128 | 390,960 → 387,316 | 174.34 → 175.32 | 0.83× | 0.77× |

The short stream used about 12% fewer requested bytes. The long stream used
about one additional allocation while requesting fewer bytes. The unary path
does not use this reservation. Its byte slope and QPS still varied across
the two binaries. For four replies, the change's paired throughput ratio
against the original server ranged from 0.47× to 1.40×. These timings do
not establish a repeatable speedup. Tonic's short-stream p99 was lower in
all six fixed-client blocks, and its long-stream throughput was higher in
all six. [Timing samples](reserve-timing.json) · [Allocation totals](reserve-allocations.json)

The follow-up used all six server orders for timing, alternating the starting
workload across blocks. The long-stream control completed 4,096 RPCs per
timed cell and 256/512 per allocation pair. The other cells used 16,384 and
1,024/2,048 respectively. All 663,552 timed RPCs and all 41,472 RPCs in
the separate allocation runs succeeded.

## Method and scope

- Linux 6.18.64, AMD EPYC 9V74, CPUs 0–3 shared by the two endpoint processes, two Tokio workers per process. The cgroup allowed four CPUs and reported zero throttle events during timing. This was one virtualized host.
- One plaintext TCP connection on loopback, eight closed-loop calls in flight, identity encoding, 1 KiB request, 1 KiB per reply. The driver checks response counts and lengths. Its zero-filled payload validates length. It does not measure noisy payloads, TLS, long streams, overload or a physical network.
- The [benchmark endpoints](../../../rpc-bench/src/main.rs) use matched, explicitly configured HTTP/2 settings including 16 MiB connection and stream windows, 1 MiB frames and TCP_NODELAY. All pairings include their real client, server, generated adapters and application handlers. These results measure whole-RPC behavior with one codec.
- Each pairing appears once in each run position and follows each other pairing once across the four blocks. Unary and streaming take turns going first. Each cell starts fresh processes. Load latency and throughput begin after connecting, with no warmup or coordinated-omission correction. CPU is process user plus system time at 100 ticks/second. Client CPU covers its process lifetime, including setup and reporting. Server CPU covers the interval when the client ran.

## Reproduce on Linux

Use Rust 1.100.0, Cargo 1.100.0 and `protoc` 35.1 on `PATH`. Run from a checkout containing this evidence. The benchmark builder verifies the clean source revision, Cargo artifact features, lockfiles, compiler and binary digest. Choose four available CPUs for the local affinity mask.

```sh
evidence="$PWD/docs/evidence/grpc-matched-endpoints-20261203"
pin=bc4f20bc9f31e64478f8383adec60897328fe3db
src="$(mktemp -d)/source"
git worktree add --detach "$src" "$pin"
out="$src/target/screen"
(cd "$src" && python3 scripts/build-rpc-bench.py --source "$pin" --no-allocation-counts --output "$out/time-build")
taskset -c 0-3 python3 "$evidence/run.py" timing "$src" "$out/time-build" "$out/time-cells"
(cd "$src" && python3 scripts/build-rpc-bench.py --source "$pin" --output "$out/alloc-build")
taskset -c 0-3 python3 "$evidence/run.py" allocations "$src" "$out/alloc-build" "$out/alloc-cells"
python3 "$evidence/summary.py" --timing "$out/time-cells/results.json" --allocations "$out/alloc-cells/results.json"
```

Each `run.py` invocation writes `results.json` plus per-cell reports, exact commands and endpoint logs under its output directory. The summary script reads the checked-in sample files by default.

For the fixed-client before/after comparison, keep the original checkout
and its two builds. Run the comparison driver from the checkout containing
this evidence so it can launch different binaries for the two roles.

```sh
change=65e44a4872940dbf874f1c88cdbebe3e385cb036
next="$(mktemp -d)/source"
git worktree add --detach "$next" "$change"
candidate="$next/target/screen"
(cd "$next" && python3 scripts/build-rpc-bench.py --source "$change" --no-allocation-counts --output "$candidate/time-build")
(cd "$next" && python3 scripts/build-rpc-bench.py --source "$change" --output "$candidate/alloc-build")
taskset -c 0-3 python3 "$evidence/run.py" timing "$src" "$out/time-build" "$candidate/compare-time-cells" --compare-server "$next" "$candidate/time-build"
taskset -c 0-3 python3 "$evidence/run.py" allocations "$src" "$out/alloc-build" "$candidate/compare-alloc-cells" --compare-server "$next" "$candidate/alloc-build"
python3 "$evidence/summary.py" --compare-server "$candidate/compare-time-cells/results.json" "$candidate/compare-alloc-cells/results.json"
```
