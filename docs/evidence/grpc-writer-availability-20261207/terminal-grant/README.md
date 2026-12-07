# Experiment: grant one ready terminal trailer

**Decision: retain the existing scheduler.** At concurrency eight with sixteen replies, granting the known-ready trailer priority moved it into the same socket write as its own DATA in 73 of 96 calls, up from eight. The two processes still needed 142 server socket writes, compared with 141 for the base. Without tracing, the candidate reduced median completion latency but increased first-reply p99, completion p99 and server CPU per call.

## Scope and results

Both builds use the locked release profile at `84a79e840bca6f58665ed1d275e9dd1063036c75`. The candidate's sole production-source difference is in [candidate.patch](candidate.patch). After buffering the entire current DATA, the candidate moves its stream to the front of the runnable queue only if there is competition, the encoder has room for another frame, the stream has no scheduled reset, and its head is a stock END_STREAM `grpc-status: 0` trailer. Scheduling still rechecks codec capacity. Completing that terminal frame removes the stream from ordinary rotation. Custom/error trailers, partial DATA, missing trailers and chained DATA retain the normal rotation.

One clean native Prost client ran on logical CPU 0 and each server on CPU 1. The clean native, candidate native and clean Tonic servers used the same benchmark, Prost codec, seed 7 full-body validation, identity encoding and loopback TCP. Two Tokio workers per process shared their respective logical CPU. All requests carried 1,024 body bytes. Both response shapes carried 4,080 HTTP/2 DATA bytes per call. One channel supported one or eight concurrent closed-loop calls. These affinities and workload differ from earlier throughput campaigns.

**Wire capture.** Two reverse-order blocks ran 32 and 64 calls per cell. Client socket bytes were independently checked against the server writes through all DATA and trailers. The writer sent one DATA frame for every burst stream in this capture. Each entry below gives base → candidate totals from both blocks.

| Replies | In flight | Calls per build | Trailers sharing a write with own DATA | Server socket writes |
|---|---:|---:|---:|---:|
| 4 × 1,009 bytes | 1 | 96 | 96 → 96 | 198 → 198 |
| 16 × 244 bytes | 1 | 96 | 96 → 96 | 197 → 197 |
| 4 × 1,009 bytes | 8 | 96 | 96 → 96 | 118 → 118 |
| 16 × 244 bytes | 8 | 96 | 8 → 73 | 141 → 142 |

The target's four block/build results were 1/32 → 25/32 and 7/64 → 48/64 shared trailers. Total writes changed 47 → 50 and 94 → 92, respectively. On both binaries and both shapes, one extra single-call 50 ms paced capture recorded a validated first reply far before completion.

**Shipping timing.** Four interleaved blocks rotated the order of both native servers and the Tonic reference. Each endpoint completed 2,048 calls in each C1 cell or 8,192 in each C8 cell. All 245,760 timed calls completed with full-body validation, the exact expected response count, first-reply samples and OK status; no timeouts, rejections, unfinished calls or cgroup-throttled periods were observed. Timing used shipping binaries, independently of the trace. In the C8 sixteen-reply cell, the following numbers are the four-run median of each endpoint's measurements and the median of four within-block percentage differences. These two forms of aggregation can have different signs.

| C8, sixteen replies | Native base | Native candidate | Tonic reference | Paired candidate change |
|---|---:|---:|---:|---:|
| Completed RPC/s | 35,105 | 33,943 | 25,889 | +1.4% (2/4 higher) |
| Completion p50, µs | 211.2 | 192.2 | 256.4 | −9.7% (4/4 lower) |
| First-reply p99, µs | 494.6 | 640.3 | 628.4 | +29.8% (4/4 higher) |
| Completion p99, µs | 527.9 | 647.2 | 696.2 | +22.9% (3/4 higher) |
| Server CPU, µs/RPC | 18.92 | 21.36 | 34.18 | +12.9% (3 higher, 1 tied) |
| Client CPU, µs/RPC | 21.32 | 20.83 | 27.37 | −3.6% (3/4 lower) |

Per-block target throughput changes ranged from −29.1% to +7.2%. For the C8 four-reply control, paired medians were −0.1% RPC/s, +1.1% first-reply p99, +1.5% completion p99 and +2.9% server CPU/RPC. Server CPU uses 100 Hz process ticks between client launch and exit. Client CPU uses reaped child resource usage. Short cells and a shared host limit precision. The allocator counter was disabled throughout. This screen does not qualify general performance or compare codec performance.

**Cancellation and mixed workloads.** A separately built native interop client passed `cancel_after_first_response`, `large_unary` and `server_streaming` against both endpoints in every control run. The existing mixed bulk/small native fairness smoke qualified none of the runs. In the repeated controls, the candidate completed 74/74 small calls in each run. The base completed 72/74 and 74/74; two first-run offers overflowed the queue, leaving p99 undefined. An earlier smoke overlapping another build is retained in `controls-shared.json`; the second base run had ten queue overflows. This smoke runs matching native endpoints from each binary and uses a different workload from the fixed-client timing screen. It does not establish a fairness improvement.

The trace changed **which** frames shared a write without reducing the total writes on this population. If more transport investigation is warranted, replay the wire check with counters for initial-only, DATA-bearing and trailing-only writes per connection, then collect a separate controlled on-CPU sample before changing arbitration again. The packet retains byte hashes and complete per-cell counts; the transient strace logs were discarded. A production change would also need fresh validation at current main. No scheduler, timer or CI change is proposed here.

## Replay

Use Linux with two logical CPUs numbered 0 and 1, `strace`, Python 3, Rust 1.100.0, protoc and the cached locked Rust dependencies. Keep this packet accessible as an absolute directory in `PACKET` and use a clean working tree at the recorded source SHA. The packet's scripts reuse the existing `docs/evidence/grpc-stream-shapes-20261203` frame decoder. Set `INTEROP` to the project's native `pbrs-grpc-interop-client` binary for the optional cancellation/fairness controls. The measured interop binary SHA-256 is recorded in each control file.

```sh
repo="$PWD"
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="$repo/target-grant"
cargo build --locked --offline --release --no-default-features --manifest-path rpc-bench/Cargo.toml
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$CARGO_TARGET_DIR/base"
git apply "$PACKET/candidate.patch"
cargo build --locked --offline --release --no-default-features --manifest-path rpc-bench/Cargo.toml
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$CARGO_TARGET_DIR/candidate"
mkdir -p /tmp/terminal-grant-replay
cd /tmp/terminal-grant-replay
for mode in wire timing; do
  python3 "$PACKET/screen.py" "$mode" --base "$CARGO_TARGET_DIR/base" --candidate "$CARGO_TARGET_DIR/candidate" --repo "$repo" --out "$mode.json"
done
python3 "$PACKET/controls.py" --base "$CARGO_TARGET_DIR/base" --candidate "$CARGO_TARGET_DIR/candidate" --interop "$INTEROP" --repo "$repo" --out controls.json
```

Run `python3 report.py` within this packet to verify the saved wire and timing populations and print all four shapes' paired results. To report a new run, place its wire/timing JSON beside copies of `report.py` and `screen.py`. The JSON retains actual per-run counts, latency observations, process CPU measurements and hashes.
