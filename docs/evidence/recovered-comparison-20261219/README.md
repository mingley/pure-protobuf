# December 19, 2026 comparisons

[Tables](../../benchmarks/README.md) · [Rebuild and check](../../benchmarks/running.md) · [Conformance](../../status.md#protobuf-compatibility)

All revisions are in the history of this repository. Build the timing
and counter binaries separately. The C arena and Rust allocator count
different kinds of allocation requests.

| Files | Revisions and scope |
| --- | --- |
| `kernel*` | `8839b7a0` against `b9cba930` and three Google builds. The earlier `kernel-fixed*` set uses `6f40bae6` before direct range iteration. |
| `packed.csv`, `shuffled.csv` | `7e037541` against `b9cba930` with the same benchmark driver. `checks-*` uses `b1f61c06` before the mixed-width reader. |
| `final-*.csv` | `8839b7a0` against the baseline `8b9cd665` and Tonic. The timing builds have counters disabled. The later `ca5ead46` preserves reset errors for blocked writes. |
| `replay.csv` | Original [handoff patch](../handoff-20261219/send-room.patch) on `b9cba930`. [Replay](../handoff-20261219/README.md). |
| `room-*`, `copy-*` | Isolated whole-write experiment `51195f6b` against `8b9cd665`. The copy runs hold the same `8b9cd665` client fixed. |
| `candidate-*` | Intermediate build `22be6a32`, including whole-write waiting, reader growth limits and the retry header check. |
| `edge-*`, `reviewed-offers.csv` | `5f938750` adds queue bounds, preclosed upload checks and wakeup after releasing the DATA locks. It still waits for whole writes. |
| `failed-offers.json` | Counts from the first native pair at `51195f6b`. The driver stopped after 195 of 10,240 offers could not start. |
| `matched-*.csv` | `8839b7a0` against `8b9cd665` and Tonic. [All offers](offered.py) count, including client queue overflows. Only successful cells have latency values. |
| `overload.csv` | [Scheduled load](offered.py) from a fixed `8b9cd665` client. The native server is `51195f6b`. Include every failed run. |
| `upload-long.csv` | [Fixed Tonic server](fixed.py) and three clients. Each run has 64 warmup calls and 16,384 timed calls, with 128 uploads per call. |

## Reading the long runs

[Fixed-client runs](fixed.py) try all six server orders twice, once per CPU
placement. Each client uses the baseline executable, including the Tonic
client. Each block contains 24 warmup calls followed by 432 timed calls per
endpoint pair. Compare servers within each block and client. First response
and completion are separate. These populations are too small to qualify p99.

The reassembly study counts explicit bytes appended to the gRPC carry
buffer. The client checks byte coverage for nonempty identity-compressed
replies. The timing run independently checks the payload and completion
count. A reduction in copying alone did not predict higher throughput.

## Resource checks

The [fairness repeats](fairness.csv) run the mixed slow-reader, reset and
bulk-transfer test by itself on the listed CPUs. The minimum is 16 bulk
messages during 32 small calls. The baseline and early candidate each
missed it once in 16 trials. The interval-based test keeps the same
threshold and skips delayed ticks. One of 32 early repeats still missed
it. That group is labeled `adjusted` because builds shared a target
directory. The separate `f204dffe` series missed once on one CPU.
An earlier full run at `5f938750` also exceeded the scheduling limit
(164 ms against 100 ms). The saved `ca5ead46` binary passed all 32
dedicated repeats and all 25 resource tests. Long-duration qualification
remains open.

```sh
cargo test --locked -p pbrs-grpc --test resource_bounds -- --test-threads=1
taskset -c 2 cargo test --locked -p pbrs-grpc --test resource_bounds \
  test_mixed_bulk_slow_idle_reset_fairness -- --exact --nocapture
PBRS_VARINT_BULK_N=500000 cargo test --locked -p pbrs --lib \
  bulk_varint_differential_campaign -- --nocapture
```

## Research behind the controls

- [Cornflakes](https://deeptir18.github.io/papers/cornflakes-sosp.pdf)
  measures when scatter-gather bookkeeping costs more than copying. The
  stream study varies message size and separates counters from timed runs.
- [Vectorized VByte Decoding](https://arxiv.org/pdf/1503.07387)
  uses continuation bits to find integer boundaries. The Rust reader uses
  a 16-byte mask and checks for adjacent continuation bits before taking
  the one- and two-byte path. It keeps scalar overflow checks for wider values.
- [eRPC §3.2](https://www.usenix.org/system/files/nsdi19-kalia.pdf) and
  [Shenango](https://www.usenix.org/system/files/nsdi19-ousterhout.pdf)
  examine scheduling costs under load. Compare queue delay, first response
  and completion separately. Neither paper's hardware results transfer
  directly to shared loopback.
