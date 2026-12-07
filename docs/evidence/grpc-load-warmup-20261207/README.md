# Same-connection application warmup for gRPC load tests

A single native or Tonic load client runs the selected full RPC shape through its already connected client before the measurement schedule starts. This check exercises the public `load --warmup-rpcs` and `load-server` commands with Prost at both ends.

All four client/server pairings completed 16 warmup calls and all 128 scheduled calls, with 128 first-response samples each. Each complete-stream and service histogram also contains exactly 128 entries. No call failed, timed out, overflowed the admission cap or remained unfinished. On each crossed pairing, a separate trace found exactly one accepted TCP socket with eight complete streams (IDs 1, 3, 5, 7, 9, 11, 13 and 15). Each stream carried 4,080 bytes of gRPC-framed DATA. The client reported three warmup successes and exactly five measured calls. A separate mismatched payload fixture stopped on warmup RPC 1/16 with INVALID_ARGUMENT, process exit 1 and no measured output file.

| Client | Server | Completed RPCs/s | Schedule lag p99 (ms) | First reply p99 (ms) | Service p99 (ms) | Completion p99 (ms) |
|---|---|---:|---:|---:|---:|---:|
| native | native | 201.2 | 1.920 | 2.130 | 0.354 | 2.136 |
| native | tonic | 198.6 | 3.963 | 6.162 | 2.207 | 6.170 |
| tonic | tonic | 201.2 | 6.911 | 23.171 | 18.920 | 23.244 |
| tonic | native | 201.2 | 1.321 | 1.525 | 0.659 | 1.531 |

Each cell ran once under light, fixed offered load. The first arrival was scheduled immediately, so 128 calls span 127 arrival intervals plus drain. Scheduler lag and service time both contribute to completion latency. These observations verify the accounting and cannot rank transport capacity or establish a tail-latency advantage.

## Reproduce

Use a Linux host with CPUs 0 and 1, Python 3, `protoc`, `strace`, `taskset` and the locked Rust dependencies. From the repository root, after applying the benchmark warmup change, run the following commands with a writable target directory. Source was `ed631498399144cceff581e0c3112f9faa493771` with the `rpc-bench` files from `63fec0e4d43df1549a0bf8e8ba79051059156aa5`. The measured executable had SHA-256 `482c0d5b73441f492f48f4beb2af59de90216a0b03315eccb9a2d61d0ac93d0e`. The local check compiled the benchmark executable at opt-level 1 and otherwise used the release dependency profile, on Rust 1.100.0. These short runs verify load accounting.

```sh
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target-warmup"
cargo rustc --offline --locked --release --no-default-features --manifest-path rpc-bench/Cargo.toml --bin rpc-bench -- -Clto=off -Copt-level=1 -Ccodegen-units=32
python3 docs/evidence/grpc-load-warmup-20261207/check.py --repo "$PWD" --binary "$CARGO_TARGET_DIR/release/rpc-bench" --output /tmp/warmup.json
```

Each untraced cell uses one connection, a 200 RPC/s constant open-loop schedule, an eight-call admission cap, full seed-7 noise-body checks, identity encoding, 1,024-byte requests and sixteen 244-byte replies. Both servers have a response channel depth of eight. There are two Tokio workers per process, with the client pinned to CPU 0 and server to CPU 1. The proof runs independently count successful TCP accepts at the server and decode the HTTP/2 bytes read by the client, requiring all response streams to deliver DATA and END_STREAM trailers. Decompress `outcomes.json.gz` for the original observations. The JSON keeps all outcome counts and every untraced cell's scheduler lag, first, service and complete-stream latency distributions. Positive warmup counts are separate from these metrics. CPU and allocations were unmeasured here.
