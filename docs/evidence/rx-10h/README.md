# Where the four-reply server spends time

**RX-10h · December 16, 2026.** At the default queue depth of eight,
pbrs waited longer than Tonic for HTTP/2 acceptance and between the first
RPC poll and submission of response headers. The first poll itself
started sooner after dispatch. Most requests had already arrived in full.

[Endpoint results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Earlier socket trace](../rx-10f/README.md) ·
[Task counts](../rx-10g/README.md) · [Samples](stages.json.gz)

## First reply as seen by the client

One unchanged pbrs client used eight calls in flight on one plaintext
loopback connection. Both servers returned four 1 KiB messages per 1 KiB
request using Prost 0.14.4. Values are medians of four block p99s in µs.
Lower is better.

| Reply queue slots | pbrs | Tonic 0.14.6 | pbrs traced | Tonic traced |
| --- | ---: | ---: | ---: | ---: |
| 8 | 860 | 554 | 1,445 | 674 |
| 1 | 509 | 663 | 534 | 471 |

Without tracing, Tonic led in all four eight-slot blocks. At one slot the
order varied, including a 19,991 µs pbrs outlier. The probes changed
timing materially. Keep both controls and the production defaults.

## Inside the server

Each cell shows the median of four nearest-rank p99s in µs, with tracing
enabled. Each interval follows one stream across the connection and RPC
tasks. Different streams can set the p99 in each row. Do not add the rows.

| From → to | pbrs, 8 slots | Tonic, 8 | pbrs, 1 | Tonic, 1 |
| --- | ---: | ---: | ---: | ---: |
| Request HEADERS read → pending accept | 52.60 | 52.08 | 29.26 | 25.72 |
| Pending → dequeued by HTTP/2 | **457.93** | **140.57** | 170.42 | 192.01 |
| Dequeued → RPC dispatch | 1.28 | 1.12 | 0.52 | 1.07 |
| Dispatch → first poll | 31.45 | 114.95 | 9.90 | 114.89 |
| First poll → headers submitted | **376.04** | **82.03** | 27.92 | 52.52 |
| Submitted → encoder | 82.65 | 87.77 | 11.59 | 53.33 |
| Encoder → socket write | 48.54 | 56.42 | 23.74 | 38.54 |
| Headers written → first reply written | 305.31 | 118.63 | 255.52 | 63.95 |

At eight slots, the final request DATA reached HTTP/2 by the first poll
in 16,330 of 16,384 pbrs streams and 16,275 of 16,384 Tonic streams.
Within those streams the first poll to header submission still took
376 vs 51 µs at p99. Restricting the comparison to streams with the same
socket read timestamp for request HEADERS and final DATA also left the
pending wait at 469 vs 136 µs.

The first poll can yield. These intervals include scheduling, lock waits
and work on other streams. To inspect the **same** slow streams across
stages, the replay also prints the mean for the slowest 1% by time from
final request read to response headers in each block. Next, separate
request validation, producer startup and submission while checking
backpressure, cancellation and early metadata delivery.

## How to reproduce

The [driver](stages.py) ran four balanced blocks of 4,096 calls per
combination of server, queue depth and tracing. All 131,072 calls
succeeded with no observed cgroup throttling. Each fresh process used
two Tokio workers on Linux CPUs 0–3. No warmup, TLS or compression.
The client checked lengths, message count and status. This diagnostic
does not measure capacity at matched offered load.

The [temporary build](prepare.py) instruments the native transport,
h2 0.4.19 and Hyper 1.11.0 in private source copies at
[`5dda141`](https://github.com/mingley/pure-protobuf/commit/5dda141618931513edd161b4017a2841d847e750).
It verifies registry archives and dependency versions. The [markers](marks.rs)
use the same raw monotonic clock as the [loopback observer](../rx-10f/socket.c).
Dispatch means entry into the native set of admitted futures or submission
to Hyper's executor. The observer skips payloads. Capture checks byte
counts, stream IDs and terminal frames. The server writes the markers after
the client finishes. The archive stores per-stream intervals in nanoseconds
in the order above, then the offsets of the last socket read and final DATA
marker from the first read. Replay checks their order and the client
histograms. It does not require a build.

```sh
d=docs/evidence/rx-10h
python3 -B "$d/test_stages.py"
python3 -B "$d/stages.py"
```

For a fresh run from the repository root, use Linux x86-64, Python 3.12,
a C compiler and Rust 1.100.0. The temporary server is for this one
dedicated loopback connection only. Add `--pilot` to run a short block
first with a separate output path.

```sh
set -eu
d="$PWD/docs/evidence/rx-10h"
out=$(mktemp -d)
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
mkdir "$out/stock-src"
git archive 5dda141618931513edd161b4017a2841d847e750 | tar -x -C "$out/stock-src"
cargo fetch --locked --manifest-path "$out/stock-src/rpc-bench/Cargo.toml"
python3 -B "$d/prepare.py" "$out/trace-src"
for arm in stock trace; do
  cargo build --locked --offline --release --no-default-features \
    --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
  cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
taskset -c 0-3 python3 -B "$d/stages.py" --capture "$out/stock" "$out/trace" \
  --data "$out/stages.json.gz"
```
