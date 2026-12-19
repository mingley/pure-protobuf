# Reassembly after stream notification changes

**Disabled.** Rejoining cut reassembly by 78% on zeros and 86% on
verified noise. Both clients lost throughput at 128 KiB. With zeros
the native client's CPU time fell 23.8%, but server CPU rose 4.2%
and first-response latency rose 2.4%. The [first trial](../) gains
did not repeat. Smaller payloads helped only with a native client.

| Payload per reply | Fixed native client | Wins | Fixed Tonic client | Wins |
| --- | ---: | ---: | ---: | ---: |
| 128 KiB zeros | 0.982× | 5/12 | 0.974× | 6/12 |
| 128 KiB noise | 0.957× | 4/12 | 0.959× | 5/12 |
| 16 KiB zeros | 1.021× | 7/12 | 0.978× | 6/12 |
| 1 KiB zeros | 1.086× | 8/12 | 0.965× | 3/12 |

Each ratio is the median of trial RPC/s divided by stock RPC/s within
the same block. Wins count blocks above parity. In the raw tables
`before` is stock, `native` is the trial server and `tonic` is Tonic 0.14.6.

The [adapted patch](current.patch) at b299e3c2 applies to
[0d0fa722](https://github.com/mingley/pure-protobuf/commit/0d0fa72260af88e87afe5767788a6996c3534a0e).
It keeps the current stream wakeup and retirement rules. A pending
message can replace an untouched prefix only when it can submit the
entire suffix. Smaller grants still make immediate progress. This
comparison predates the saturated admission change at 86be246f.

## Fixed-client copy counts

[Zero-filled](zero.csv) · [Verified noise](noise.csv) · [First trial](../)

Six matched blocks per input. The [same fixed client](../README.md#method)
receives 302,008,320 protobuf payload bytes in each cell. Counters include
any partial prefixes appended to the carry buffer. MB is decimal.
Changes use the median of paired percentages against the stock server.

| Input | Server | Median MB | Min MB | Max MB | Change |
| --- | --- | ---: | ---: | ---: | ---: |
| Zeros | Stock | 136.06 | 111.42 | 162.67 | — |
| Zeros | Trial | 29.36 | 23.33 | 40.11 | −78.1% |
| Zeros | Tonic | 0.98 | 0.26 | 1.31 | −99.3% |
| Noise | Stock | 130.56 | 99.62 | 195.70 | — |
| Noise | Trial | 19.92 | 4.06 | 34.74 | −86.4% |
| Noise | Tonic | 1.64 | 1.18 | 2.10 | −98.8% |

## Throughput without counters

[Per-case comparisons](cases.md) · [128 KiB](large/samples.csv) ·
[128 KiB noise](noise/samples.csv) · [16 KiB](frame/samples.csv) ·
[1 KiB](small/samples.csv)

Two fixed clients and three servers, all using Prost 0.14.4. For each
size, six server orders and two CPU placements give twelve blocks.
The client always uses the unmodified executable. Each combination uses
one connection, four calls in flight, 24 warmups, then 432, 1,024 or
4,096 calls for large, frame and small inputs respectively. Each call
streams 64 replies. The 16 KiB payload crosses the default HTTP/2 frame
boundary once protobuf and gRPC headers are included. CPU and latency
deltas compare to stock with the same client. CPU includes warmup. The
runner verifies first and final latency counts and suppresses p99 in the
table because each cell has fewer than 10,000 measured calls.

## Correctness and replay

All 1,534 tests in 27 binaries passed, with two separate campaigns
ignored. Eight focused cases cover capacity wakeup, progress with a
one-byte grant, owner release, peer cancellation, short messages,
frame limits and matching the untouched prefix. Strict all-feature
Clippy passed. The [interop results](interop.csv) matched all 180 previous
outcomes including 34 unsupported cases. Both clients again completed
seven retry calls in nine attempts.

Use the [benchmark prerequisites](../../../../benchmarks/running.md#grpc)
and `build_rpc` function. Both measured server builds used the same
source path, cleaning the three local packages between builds. Confirm
all three recompiled. The clean trial differs from the base only by the
[patch](current.patch).

```bash
d="$PWD/docs/evidence/scheduling-20261219/intact/repeat"
base=0d0fa72260af88e87afe5767788a6996c3534a0e
build_rpc 8b9cd665556cab53712d79c20551779702a84075 copy --features copy-counts
git worktree add --detach "$run/src" "$base"
for role in before rejoin; do
  if [[ $role == rejoin ]]; then git -C "$run/src" apply "$d/current.patch"; fi
  args=(--release --manifest-path "$run/src/rpc-bench/Cargo.toml" --target-dir "$run/target")
  cargo clean "${args[@]}" -p pbrs -p pbrs-grpc -p pbrs-rpc-bench
  cargo build --locked "${args[@]}"
  cp "$run/target/release/rpc-bench" "$run/$role"
done
for input in zero noise; do
  opts=()
  if [[ $input == noise ]]; then opts+=(--noise); fi
  python3 -B bench/rpc.py "$run/rejoin" "$run/copy-$input" --before "$run/before" \
    --blocks 6 --cpus 1,2 3,4 --copy-client "$run/copy" --first-response \
    --bytes 131072 --replies 64 --in-flight 4 --calls 36 "${opts[@]}"
  cp "$run/copy-$input/samples.csv" "$run/$input.csv"
done
python3 -B "$d/../report.py" "$run" --copies
python3 -B "$d/../report.py" "$d" --copies
python3 -B "$d/replay.py" "$run/timed" "$run/before" "$run/rejoin"
python3 -B "$d/replay.py" "$d"
```

| Executable | SHA-256 |
| --- | --- |
| Stock | `732e25dafd8f547e5b9487146c11450f96d8341c6061ac34ae4521e360dae3d8` |
| Trial | `a9f07ed6e6cb59d0b3f091c5fe2da9b400f23dd0c59b1b6bb8f2c39172926f61` |
| Copy client | `e600f23f12ff1c797c1af9db1b0a3cf56c0e4bdcb221ff36ac42264a9c9c3a89` |
