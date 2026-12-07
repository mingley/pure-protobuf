# Native server writer availability with 4,080-byte responses

This is a local scheduling diagnostic for commit `84a79e840bca6f58665ed1d275e9dd1063036c75`. A clean native Prost client drives an instrumented native Prost server over plaintext loopback TCP. Both use the same commit and the locked rpc-bench dependencies. Four replies with 1,009 body bytes and sixteen with 244 both carry 4,080 HTTP/2 DATA payload bytes, including protobuf and gRPC framing. One connection has either one or eight calls in flight. The second block reverses the first block's cell order. Two single-call cells add a 50 ms pause between consecutive replies.

## Recorded result

All 386 calls succeeded and delivered 3,860 full-body-verified replies. Both burst shapes had their own trailer at the queue head on all 384 final DATA handoffs. The encoder had no pending chained DATA or continuation at any of them.

| Burst shape | Concurrency | Successful calls | Entire stream in one DATA | Encoder ready after final DATA | Own trailer scheduled next | Underlying write(s) before own trailer |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 × 1,009 | 1 | 96 | 96 | 96 | 96 | 0 |
| 16 × 244 | 1 | 96 | 96 | 96 | 96 | 0 |
| 4 × 1,009 | 8 | 96 | 92 | 96 | 77 | 1 |
| 16 × 244 | 8 | 96 | 88 | 83 | 18 | 68 |

For sixteen replies at concurrency eight, the next scheduled stream frame was another stream's DATA 64 times and another stream's trailer 14 times. Of 68 calls with an intervening write, 13 already lacked the 4,105 bytes of required headroom and 55 had sufficient headroom but another stream ran first. The latter combination occurred in both reversed blocks (18/32 and 37/64). On four replies at the same concurrency, another stream sometimes ran first too (19/96), but only one call had an intervening write. These are underlying writes between two scheduler events. The per-frame wire trace from the earlier, different workload is [available separately](../grpc-data-chain-boundary-20261207/README.md).

When paced at 50 ms, the two single calls produced one DATA per reply. Each first reply arrived in under 1 ms, and completion took 154 ms and 791 ms respectively. These two observations only establish delivery before completion.

The native scheduler requeues a stream with remaining frames at the ordinary queue tail after DATA (`pbrs-grpc/src/h2_backend/proto/streams/prioritize.rs` at source lines 1118–1122). A candidate prioritized one already queued stock terminal trailer when the encoder still had capacity after DATA. Grouping improved on the target case, but 141 writes became 142, first-reply p99 rose 29.8% and server CPU/RPC rose 12.9%. The shipping scheduler keeps ordinary queue order. [Candidate, wire comparison and Tonic controls](terminal-grant/README.md)

The follow-up compared the contents of actual socket writes across the shipping
server, the trailer-priority experiment and Tonic, then sampled server user CPU
in separate runs. Both native schedulers wrote initial response headers alone
96 times on the sixteen-reply, eight-concurrent workload.
[Write counts, byte composition and CPU profiles](write-mix/README.md)

At initial header selection, none of 392 streams already had its own first
DATA in the writer queue. All 192 sixteen-reply bursts produced eight
messages in their first drain. [Producer and writer observations](first-data/README.md)

## Replay

Run in a disposable checkout of the indicated commit on Linux with Rust 1.100.0, protoc, Cargo dependencies and two available logical CPUs. Use a release target outside the checkout. `instrument.patch` is diagnostic source only.

```sh
export CARGO_TARGET_DIR="$PWD/target-writer-diagnostic"
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
cargo build --offline --locked --release --no-default-features --manifest-path rpc-bench/Cargo.toml
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$CARGO_TARGET_DIR/clean-client"
git apply /path/to/instrument.patch
cargo build --offline --locked --release --no-default-features --manifest-path rpc-bench/Cargo.toml
taskset -c 0,1 python3 /path/to/screen.py --client "$CARGO_TARGET_DIR/clean-client" --server "$CARGO_TARGET_DIR/release/rpc-bench" --output /tmp/writer-cells.json
python3 /path/to/screen.py --check --output /tmp/writer-cells.json
```

For the recorded run, invoke `python3 screen.py --check` alongside `cells.json`. The checker verifies each stream had initial HEADERS, one or more DATA frames totaling exactly 4,080 bytes and a terminal END_STREAM HEADERS. The client validates every reply's decoded full-body bytes, expected count and terminal status, with one first-reply observation per successful call. The paced cells compare first and completion using the same scheduled/actual start in closed-loop mode. Absolute time values are retained only for these single-call liveness controls.

## Observation format

Each `events` line in the raw JSON has nine space-separated fields, in connection scheduler order.

1. Frame handed to the encoder. H is initial response HEADERS, D is DATA and T is END_STREAM HEADERS.
2. HTTP/2 stream ID.
3. DATA payload bytes handed to the encoder, zero for HEADERS.
4. Own stream's queue head after popping DATA, while holding the stream lock. T means END_STREAM HEADERS, D means more DATA, and a dash means empty. HEADERS rows always have a dash in this field.
5. Bytes of encoder buffer headroom immediately after encoding.
6. Encoder's minimum headroom to accept the next frame.
7. Pending encoder item, where 0 is none, 1 is DATA and 2 is a HEADERS continuation.
8. Connection-wide count of previous successful nonempty underlying AsyncWrite operations, sampled as the scheduler hands off each frame. A difference between two samples shows at least one completed write between those handoffs. It does not identify individual bytes in that write. HTTP/2 control frames emitted outside this stream scheduler can also contribute.
9. Bit mask of scheduler stops after this frame and before the next observed frame. Values accumulate across polls. Bits 1/2 mean idle/complete, 4 means encoder full and 8 means the temporary retired-owner array filled (allowing an unlock without requiring a write). Zero means no observed stop.

The reducer identifies the last DATA separately for each completed stream. A queued trailer is eligible for scheduling, subject to capacity and other runnable streams. The counters do not measure syscall cost, time under the lock, throughput or production tail latency. The diagnostic changes code generation and adds work inside the lock. Counts can vary by scheduling even on the same machine. This run has no Tonic endpoint; the earlier comparison and wire trace remain separate.
