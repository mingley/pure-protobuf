# Runtime and gRPC handoff · December 19, 2026

> This is a dated record. For open work today, read [TODO](../../../TODO.md)
> and the [gap audit](../../gap-audit.md).

This handoff describes [`b9cba930c`](https://github.com/mingley/pure-protobuf/commit/b9cba930c76e5b804f35cc17a978ac4ef580233e). See the [current comparison](../../benchmarks/README.md) for subsequent results.
The [longer DATA trials](../recovered-comparison-20261219/README.md#reading-the-long-runs)
confirmed the reduction in copied bytes but lost throughput with both
fixed clients. The whole-write experiment remains disabled.

The work from `ca3153873` through `c9fd3ea92` and the integrated source at
`c39a8b47b` is in the history of `main`. If you have edits based on the old
revision, open a separate checkout to compare them safely.

```sh
git fetch origin main
git worktree add --detach ../pbrs-handoff origin/main
cd ../pbrs-handoff
git merge-base --is-ancestor c9fd3ea92 HEAD
```

## What landed

| Area | Where to start |
| --- | --- |
| Google Rust kernel | `e987eb51b` validates fresh messages before deferring editable storage. Check [frame ownership](../../upb.md), repeated byte views, map decoding and arena reuse together. |
| Native Rust | `c9fd3ea92` covers packed values and short children. `ede107596` adds Edition 2024 STRICT visibility checks. |
| Server and client | `1fe6219be` includes bounded HTTP/2 writes, fair routing and concurrent [Greeter](../../../examples/greeter) streams. `f749fdd47` includes watch recovery, redial backoff and default [service configuration](../../service-config.md). |
| Interoperability | `5d62385af` compares [retry and replay](../../../tests/interop/README.md#retry-replay-and-throttling) against grpc-go. Both clients completed seven calls in nine attempts. `b34dbc021` covers TLS with one pending upload slot. |
| Benchmarks | `2e9b0d891` separates verified and materialized work with matching Google bindings. `c39a8b47b` matches connections and payloads in paired RPC runs. |

The [published comparisons](../../benchmarks/README.md) identify their own revisions.
The integrated source still needs fresh comparisons against C upb and Tonic/Prost.
Keep a fixed peer when changing one endpoint. Measure parse, full read, first
edit and retained memory separately. See the [open checks](../../gap-audit.md)
and [benchmark procedure](../../benchmarks/running.md).

## Verify the checkout

Use a fresh absolute output directory for each kernel run. The generated
consumer tests support protoc 35.1 and 36.1. Use 35.1 for comparisons.

```sh
cargo test --locked -p pbrs -p pbrs-grpc --lib
bash bench/kernel.sh "$PWD/target/verified-test" --test
bash scripts/conformance.sh --testee rust-out-formats
(cd tests/interop/go && go run -mod=readonly ./retry)
bash scripts/grpc-interop.sh
```

The [v35.1 conformance results](../../status.md#protobuf-compatibility) cover
schemas through Edition 2023. Native and Google Rust with the formats adapter
passed all 6,540 cases. Both binary-only variants skip JSON and text. Without
extension registration, the recommended run also fails UTF-8 extension 133.

## Next experiment · server streaming

Senders now [wait for room for a whole message](../bulk-data-20261231/README.md).
Messages of 1 MiB still trail Tonic. The rest of this section describes the
original trial.

The [copy counts](reassembly.csv) come from a
single diagnostic per cell on shared Linux loopback. Each cell ran 36 native
RPCs with Prost, one plaintext connection, two workers per endpoint and no
compression. With 64 KiB replies, waiting for room for one message lowered
client reassembly copies from 76,948,656 to 1,114,253 bytes. With 128 KiB
replies, the counts were 120,986,875 and 1,179,720 bytes. Scheduling affects
the counts.

Use a separate checkout at the handoff revision for the original experiment. The replay uses the full benchmark
driver and writes `copies.csv` and per-process logs into a new directory.

```sh
git worktree add --detach ../pbrs-replay b9cba930c
cd ../pbrs-replay
evidence=docs/evidence/handoff-20261219
git apply "$evidence/send-room.patch"
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml \
    --bin rpc-bench --features copy-counts --target-dir target/room
python3 "$evidence/replay.py" target/room/release/rpc-bench target/room-observations
git apply -R "$evidence/send-room.patch"
```

Only wait for room in the bounded local queue. Waiting for peer credit for an
entire message can stall a stream whose window is smaller than the message.
Check excess wakeups, sibling streams, slow readers, resets and cancellation.
Measure CPU, first reply and p99 under matched load with plaintext, TLS and gzip.

## Other experiments

The [patches](.) are independent trials against
`c39a8b47b`. Apply one at a time. None is enabled in the checkout.

| Patch | What to verify |
| --- | --- |
| `read-size.patch` | Compare HTTP/2 read sizes and retained capacity after a large response followed by small ones. |
| `map-scan.patch`, `map-spare.patch` | Test the linear scan threshold and first-edit capacity separately. Include misses, duplicate keys and retained bytes. |
| `packed-portable.patch` or `packed-bmi2.patch` | Compare changing short and mixed-width inputs, CPU dispatch, fallback behavior and binary size. |
| `balanced-dial.patch` | Measure allocations on an admitted handshake and test a stalled first connection under load. |
| `closed-enum.patch` | Check Edition 2024 repeated and map closed enums against upstream behavior before enabling native code generation. |
