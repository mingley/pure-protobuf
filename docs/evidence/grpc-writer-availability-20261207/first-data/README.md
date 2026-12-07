# Was first DATA ready when the native writer selected initial HEADERS?

**Keep immediate initial HEADERS and the current frame scheduler.** The writer had encoder room on every call, but its own first DATA was available on **0 of 392 calls** when it selected initial HEADERS. At least one successful connection write occurred before each stream's first DATA handoff. A scheduler rule that groups already-queued first DATA with headers would therefore have had zero eligible calls in this capture.

| Burst shape | In flight | Calls | Channel already nonempty before header submission | First nonblocking receive nonempty | First returned batch | Batch recorded by HEADERS selection | Own DATA queued |
|---|---:|---:|---:|---:|---:|---:|---:|
| 4 × 1,009 bytes | 1 | 96 | 0 | 0 | 4 on 96 | 0 | 0 |
| 4 × 1,009 bytes | 8 | 96 | 0 | 0 | 4 on 96 | 0 | 0 |
| 16 × 244 bytes | 1 | 96 | 0 | 0 | 8 on 96 | 0 | 0 |
| 16 × 244 bytes | 8 | 96 | 0 | 0 | 8 on 96 | 12 | 0 |

All 392 RPCs completed, including the controls, with 3,920 decoded and validated replies. For sixteen replies/C8, the first nonblocking receive had already returned zero when the writer selected headers on all 96 streams. In 12 cases (6/32 and 6/64), the asynchronous receive had subsequently produced its first eight messages before that selection. Those items still had not reached the writer's DATA queue. The other 84 streams had no completed first batch recorded at that instant. The probe does not locate the producer's exact send time in the interval between observations.

A write carrying initial HEADERS can also carry a **different** stream's frames. At four replies/C8, 46 of the 96 initial HEADERS in this instrumented capture were handed to the encoder in the same interval between successful writes as another stream's DATA or trailers. At sixteen replies/C8 the count was zero. The [separate byte-verified shipping capture](../write-mix/README.md) counted 8 versus 96 initial-only writes across these shapes. The two captures used different observers and these counts need not agree.

Both ordinary paced controls received the first reply within 0.33 ms; completion followed at 154 ms for four replies and 800 ms for sixteen. The deliberately slow producer controls each recorded zero buffered items at submission and zero same-stream DATA at HEADERS selection on all three calls. Their median first replies arrived at 55 ms and 88 ms, respectively. These observations verify control behavior; they are unsuitable for comparing speed.

**Next bounded experiment.** Compare benchmark response channel depth 8 with depth 16 at the same 4,080 DATA bytes, on both native and Tonic. The sixteen-reply native service filled exactly the depth-eight first batch on all 192 burst calls; four replies fit in that same batch on all 192 controls. Record first and subsequent receive counts, producer sends that actually return Pending, and uninstrumented first/completion tails and endpoint CPU before attributing a cost to a second handoff. This tests application-to-drain work and keeps header delivery independent of the producer.

## Observation points

This local diagnostic extends the existing [connection writer probe](../README.md) at commit `84a79e840bca6f58665ed1d275e9dd1063036c75`. One clean native Prost client on logical CPU 0 calls one instrumented native Prost server on CPU 1. Each cell has a fresh process and connection, two Tokio workers per process, closed-loop load, identity encoding, a 1,024-byte request and full-body seed-7 validation. Four 1,009-byte or sixteen 244-byte replies both produce 4,080 gRPC-framed DATA payload bytes per stream. A 32-call block reverses order in the 64-call block.

* Immediately before submitting initial response HEADERS, the server samples the application response channel's buffered item count. The channel can hold eight messages.
* On the first drain iteration it records the exact count returned by the existing nonblocking `try_recv_many`. A zero takes the existing asynchronous receive path; the following poll can complete immediately. After first items have been received, but before encoding the batch, it records that count.
* Under the writer's existing stream lock, immediately after popping the initial response HEADERS, the probe reads the next **same-stream HTTP/2 frame** and the application observations published so far. It retains the actual post-HEADERS encoder capacity, next handoff, successful underlying write counts and final stage values. Application events publish a packed atomic word per HTTP/2 stream ID. Results are written once the connection is dropped.

The two single-call paced controls use the benchmark's ordinary 50 ms pauses **between** replies; first delivery still occurs before the other replies. Two further controls deliberately pause only the spawned application producer for 50 ms before its first reply, then use 5 ms inter-reply gaps (three calls per shape). The handler returns its stream immediately in every case and the normal initial header path executes without waiting for a message. The capture is diagnostic: it adds instructions, atomic observations and an extra stream-ID lookup, which can change scheduling. Its counts do not measure throughput or production latency.

## Replay

From a disposable checkout of the pinned commit, freeze the clean rpc-bench release binary first. Apply the two diagnostic patches in order; `initial-data.patch` extends the earlier connection probe. Use absolute paths to this packet (`PACKET`) and a checkout containing the committed evidence harness (`EVIDENCE_REPO`). The workspace only needs its existing locked Cargo dependencies, Linux taskset, Rust 1.100.0 and protoc.

```sh
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="$PWD/target-first-data"
cargo build --locked --offline --release --no-default-features --manifest-path rpc-bench/Cargo.toml
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$CARGO_TARGET_DIR/clean"
git apply "$PACKET/../instrument.patch"
git apply "$PACKET/initial-data.patch"
cargo build --locked --offline --release --no-default-features --manifest-path rpc-bench/Cargo.toml
python3 "$PACKET/observe.py" --repo "$EVIDENCE_REPO" --client "$CARGO_TARGET_DIR/clean" --server "$CARGO_TARGET_DIR/release/rpc-bench" --out /tmp/first-data.json.gz
python3 "$PACKET/observe.py" --check --out /tmp/first-data.json.gz
```

Run `python3 observe.py --check` to verify the captured packet. In its gzip JSON each event retains the nine fields defined by the [original probe](../README.md), with the own-queue field now sampled for initial HEADERS as well as DATA. Two appended words hold application-stage data at initial HEADERS dequeue and at connection close. The low, middle and high bytes store pre-submit channel depth, first nonblocking count and first returned batch, each plus one. A zero byte is an observation still pending. The bounded slot array is private to the single-connection fixture.
