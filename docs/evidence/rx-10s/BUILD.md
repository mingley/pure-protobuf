# Reproduce the fixed-rate streaming pilot

From the repository root on Linux x86-64, use Python 3.11+, a C compiler,
`taskset`, Rust 1.100.0, protoc 35.1 and cached locked dependencies.
Use an idle host with CPUs 0–3 available and readable cgroup v2 CPU counters.
Keep timing and the observer in separate runs.

## Build just the stock executable

The saved captures reuse the [RX-10q stock build](../rx-10q/BUILD.md)
at [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
for **both** processes and servers. The native client, native baseline
and repeat, and Tonic server run the same `rpc-bench` executable. This
uses the locked release profile with thin LTO and one codegen unit.
The [RX-10r socket probe](../rx-10r/socket.sh) attaches only to the
server in the separate writes diagnostic.

```bash
set -euo pipefail
d=docs/evidence/rx-10s
out=$(mktemp -d)
mkdir "$out/src"
pin=525860a3da24bd3d6e6dfd247827aec976c593e3
git archive "$pin" Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc proto rpc-bench \
    protobuf-tonic examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/src"
CARGO_TARGET_DIR="$out/target" RUSTUP_TOOLCHAIN=1.100.0 \
    cargo build -j1 --offline --locked --release --no-default-features \
    --manifest-path "$out/src/rpc-bench/Cargo.toml"
cp "$out/target/release/rpc-bench" "$out/stock"
bash docs/evidence/rx-10r/socket.sh "$out"
```

## Capture and replay

```bash
taskset -c 0-3 python3 -B "$d/fixed.py" "$out/stock" --rebuild --output "$out/timing.gz"
taskset -c 0-3 python3 -B "$d/fixed.py" "$out/stock" --rebuild --writes "$out/writes.so" \
    --output "$out/writes.gz"
python3 -B "$d/replay.py" "$out/timing.gz" --stock "$out/stock"
python3 -B "$d/replay.py" "$out/writes.gz" --writes --stock "$out/stock" --probe "$out/writes.so"
```

For the exact saved executable and probe, omit `--rebuild` on capture
and `--stock` and `--probe` on replay. With local builds the driver pins
the new hashes before launching any traffic and checks them again
after the last job. Rebuilds can produce different hashes.

## Design fixed before capture

Each cell runs the three server arms in all six orders. Every arm
appears twice in each position. Each launch uses fresh processes with
two Tokio workers each, client CPUs 0–1 and server CPUs 2–3, one
plaintext loopback connection and at most eight RPCs in flight. Both
peers use Prost, identity compression and 1 KiB noise bodies with seed
7. Each successful RPC checks request content, all four replies and
final status. The server channel has either one or eight slots.

| Reply gap | Offered/s | Timing per launch | Separate probe per launch |
| --- | ---: | ---: | ---: |
| Burst | 500 | 640 | 128 |
| 10 ms | 50 | 64 | 16 |

The first arrival is due immediately. The remaining arrivals are due every
2 ms or 20 ms regardless of earlier completions. Throughput uses successes
divided by measured duration through drain. First and final latency start
at the scheduled arrival, including time until the load task starts.
On a 64-call paced launch the p99 is the second-largest sample.

[Replay](replay.py) keeps rejected launches in the capture. For comparisons
we require every offer to succeed, every response sample to be present,
zero CPU quota throttling, every launch's maximum scheduling lag at most
10% of its completion p50 and each block's maximum achieved rate within
2% of its minimum. A failure excludes the whole cell. Median and p99 lag
checks explain why a cell missed the stricter maximum-lag screen. These
are diagnostics for the [benchmark contract](../../benchmark-contract.md#41-coordinated-omission-prevention).

For timing, client and server CPU are separate child-process user plus
system totals from `RUSAGE_CHILDREN`, divided by successful calls per
launch. The client exits and is reaped first. The next increment follows
server termination. Both figures include the affinity launcher, startup
and shutdown. Client totals also include serializing the results.

The separate socket probe counts positive server writes including control
frames and nonempty DATA frames per completed RPC. The client adds
`--trace-offers` for every scheduled call in this mode. The
[offer validator](offers.py) checks due time, the pre-admission timestamp,
task start and finish, outcomes, permit bounds and latency quantiles.
Task finish may precede the release of its permit. The timing runs enable
neither observer.
