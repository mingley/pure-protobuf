# RX-10d · When a small server stream fits in the queue

**Keep the spawned producer as the comparison default.** On this shared
host, queuing replies inside the handler lowered native server CPU per
covered completion in three of four blocks, but native completion p99
increased in three of four timing blocks. Tonic also had mixed results.
Choose the tiny greeter pattern for simple, bounded code. Measure the
actual service before choosing it for latency.

## Dev-loop results on 2026-12-12

Each series follows block order. The budget requires at least 99% of
offers served, no failed or timed-out RPCs and completion p99 at most
5 ms in the same timing run. Latencies start at scheduled send. Offers
rejected by the client before dispatch count against admission. Every
admitted RPC succeeded. Successful/s includes drain time.

| Server | Producer | Passed | Rejected of 16,384 | Successful/s | Completion p50 (ms) | Completion p99 (ms) |
| --- | --- | ---: | ---: | --- | --- | --- |
| Native | Spawn | 4/4 | 0 | 7981, 7992, 7978, 7996 | 0.939, 0.891, 1.030, 0.972 | 2.055, 1.622, 2.742, 2.054 |
| Native | Inline | 2/4 | 844 | 7975, 7480, 6854, 7990 | 0.841, 1.031, 0.874, 0.787 | 2.354, 12.377, 47.120, 1.536 |
| Tonic | Spawn | 2/4 | 1,033 | 6891, 7985, 7980, 7067 | 1.252, 0.911, 0.906, 1.350 | 30.716, 1.731, 1.701, 14.224 |
| Tonic | Inline | 4/4 | 0 | 7992, 7990, 7987, 7984 | 0.850, 0.850, 0.875, 0.948 | 1.534, 1.525, 1.743, 1.755 |

All four misses had elevated client scheduling lag **and** slow service
after dispatch. For example, native inline block 3 had 35.391 ms lag p99
and 19.254 ms post-dispatch p99. The quantiles cannot be added. The cgroup
recorded zero throttles. The run cannot separate host contention, client
scheduling and server work. In the paced controls both servers delivered all
128 calls. First-reply p99 was 2.440 ms native and 1.615 ms Tonic, well
before median completion at 34.668 and 34.109 ms respectively.

| Server | Producer | Completions in CPU windows | Client CPU (µs) | Server CPU (µs) | Server allocation calls |
| --- | --- | --- | --- | --- | --- |
| Native | Spawn | 4096, 4096, 4096, 4096 | 33.34, 29.64, 27.00, 28.70 | 24.88, 23.24, 20.18, 20.67 | 14.87, 14.85, 14.86, 14.90 |
| Native | Inline | 4096, 4096, 4096, 3840 | 22.58, 23.41, 21.30, 31.89 | 15.56, 13.78, 14.13, 22.72 | 14.74, 14.74, 14.74, 14.76 |
| Tonic | Spawn | 4096, 3968, 3712, 3968 | 35.58, 30.08, 33.26, 29.82 | 35.76, 29.22, 32.57, 25.74 | 42.26, 42.26, 42.25, 42.25 |
| Tonic | Inline | 4096, 3712, 4096, 4096 | 37.47, 36.14, 24.11, 24.51 | 35.82, 27.88, 21.06, 21.96 | 42.27, 42.28, 42.26, 42.26 |

Values are per covered completion in **separate sweeps**. The
[clock hook](../grpc-four-reply-offered-load-20261207/wire_cpu.c)
samples both processes at the last warmup trailer and every 128 completed
responses on the client socket. Boundary calls can overlap those windows.
The [glibc counter](../grpc-four-reply-offered-load-20261207/allocation_count.c)
covers successful `malloc`, `calloc` and `realloc` requests on one side
at a time. The replay shows exact allocation windows, requested bytes,
client counts, rejections and per-core usage. Several instrumented runs
also lost offers. Avoid attributing the observed difference to a single
allocation, wake or kernel operation.

**Next experiment.** Establish generator headroom on isolated cores with
a [pacing control](../grpc-constant-pacing-20261211/README.md). Require
matched admissions before comparing CPU. Keep the same producer for both
servers and trace the time from first send to first drain, including worker
migration. This single rate cannot establish capacity, a 3× speedup, TLS
performance or a client ranking.

## What changed in the experiment

[RX-10c](../rx-10c/README.md) found a wait before the first reply on the
native server. This dev-loop diagnostic changes how the **application**
produces four small, ready replies. It does not time a specific wake or
change either transport. The [greeter recipe](../../guides/rpc-shapes.md#reading-a-stream)
shows the pattern with three short greetings and a fixed byte bound.

The [scratch patch](producer.patch) puts both strategies in the same
server binary for native and Tonic. Both create the same task body and
bounded queue. One spawns the producer. The other awaits that body in the
handler when all replies fit and there is no pacing delay. This changes
scheduling, overlap and occupancy together. The READY field records the
setting. The branch follows from the known count, depth and gap. There is
no timed per-call tracing. A nonzero gap always takes the spawned path.

The client stays on unmodified [9126b32](https://github.com/mingley/pure-protobuf/commit/9126b32966210fbbac4fb9178ee9453b9e3fb39b).
The server starts from the same commit. Both use Prost 0.14.4, Tokio 1.53.1
and the same schema, with Tonic 0.14.6 as the server peer. Each process
has two Tokio workers on one logical CPU. The client uses CPU 1 and the
server CPU 4 on separate cores. This is plaintext loopback with identity
compression. Both endpoints check every byte of the 1 KiB request and
four 1 KiB replies against deterministic noise with seed 7. The response
queue holds eight messages. The [driver](../grpc-four-reply-offered-load-20261207/screen.py)
uses one connection, up to 32 live calls, 32 warmups and a constant schedule
of 4,096 offers at 8,000/s per burst. The client sets a five-second RPC
timeout [in code](https://github.com/mingley/pure-protobuf/blob/9126b32966210fbbac4fb9178ee9453b9e3fb39b/rpc-bench/src/main.rs#L2467)
despite the archived `--timeout-secs=2` argument.

The [schedule](capture.py) puts every combination in each slot once,
reversing producer order within each server twice. Every cell starts fresh.
Uninstrumented timing, CPU, client allocations and server allocations each
get four blocks. Two final delivery controls use eight warmups, 128 offers
at 200/s and 10 ms pauses between replies.

## Replay

From the repository root, Python 3.10+ checks the [saved cells](cells.json.gz)
and prints each run, including counts, throughput through drain, scheduled
first-reply and completion p50/p99, scheduling lag, CPU and allocation windows.

```sh
proof=docs/evidence/rx-10d
python3 -B "$proof/test_replay.py"
python3 -B "$proof/replay.py"
```

To repeat locally on Linux x86-64 with glibc, cgroup v2, `taskset` and
CPUs 1 and 4 on separate cores, run the following from a clean checkout.
This capture used rustc 1.100.0, protoc 35.1, GCC 14.2.0 and Python 3.12.14.
The script leaves the checkout untouched. Build paths can change binary hashes,
so pass the local build directory when verifying a fresh run.

```sh
set -eu
proof="$PWD/docs/evidence/rx-10d"
hooks="$PWD/docs/evidence/grpc-four-reply-offered-load-20261207"
rev=9126b32966210fbbac4fb9178ee9453b9e3fb39b
out=$(mktemp -d)
mkdir "$out/work"
git archive "$rev" Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml \
  build.rs src proto vendor protobuf-tonic rpc-bench pbrs-grpc examples README.md |
  tar -x -C "$out/work"
(
  cd "$out/work"
  export CARGO_TARGET_DIR="$out/target"
  cargo build --release --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench --no-default-features
  cp "$out/target/release/rpc-bench" "$out/base"
  git apply "$proof/producer.patch"
  cargo build --release --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench --no-default-features
  cp "$out/target/release/rpc-bench" "$out/server"
)
for name in wire_cpu allocation_count; do
  cc -Wall -Wextra -Werror -O2 -fPIC -shared "$hooks/$name.c" -o "$out/$name.so"
done
python3 -B "$proof/capture.py" "$out" "$out/cells.json.gz"
python3 -B "$proof/replay.py" --build "$out" --results "$out/cells.json.gz"
```
