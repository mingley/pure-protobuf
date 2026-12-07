# Unary Prost server allocations during request mapping

A generated native/Prost service maps the inbound message before calling its handler. On a TCP request, the old mapping also built the HTTP extension map even when the handler only took the message. Its three allocations requested 32, 64 and 148 bytes. Deferring publication until the extension map or public request parts are read eliminated all three allocations in an isolated comparison of the production mapping code. [Generated service](../../../src/codegen/prost_stubs.rs) · [Request envelope at the measured change](https://github.com/mingley/pure-protobuf/blob/b19d35a153725fc7391c33ba6c1a0f51293f6b09/pbrs-grpc/src/request.rs)

## Real TCP attribution

Both server routes used the same shipping executable, Prost schema, unary handler behavior, identity encoding and fixed native client. Each fresh server ran on CPU 4 with its client. A constant offered rate of 128 RPC/s, capacity 96, one connection, eight successful warmup calls and full deterministic request/response body validation were common to both. We reversed both shape and endpoint order in the second block. All 2,048 measured RPCs and 256 warmups succeeded across 32 cells. Earlier exploratory capacity-eight cells rejected four and two offered calls under stack collection. Those incomplete attempts prompted the common capacity of 96 in both recorded blocks.

| 1,024-byte request and response | Native block 1 / 2 | Tonic block 1 / 2 |
| --- | ---: | ---: |
| Server allocator entries per added RPC | 9.86 / 9.56 | 35.89 / 36.08 |
| Server requested bytes per added RPC | 12,881 / 12,843 | 24,188 / 24,518 |
| Entries at native request-map connect-info site | 3 / 3 | 0 / 0 |
| Bytes at that site | 244 / 244 | 0 / 0 |

For each transport and payload geometry, the slope is the difference between the 96- and 32-call fresh process totals, divided by 64. The hook also covers connection setup, warmup and client disconnect. Connection allocation variation can affect the total slope. At the specific site, all eight native pairs showed exactly three entries and 244 bytes per added RPC, including zero-body, request-only and response-only controls. The Tonic endpoint serves as an independently implemented, same-codec control. The symbolized native stack includes request mapping, once-only publication and insertion of connect info.

The largest native per-call requested sizes in the 1 KiB shape remained in the unary handler future and service dispatch, at 3,840 and 3,632 bytes respectively on the profiled binary. The 1,024-byte Prost request field allocation, 1,024-byte application response body and 1,035-byte contiguous response frame had separate allocation sites. These counts provide no elapsed-time or CPU speedup estimate.

## Source-level control

The mapping implementation and Prost stub generator are identical between the measured server base and source `ef55ff1be55fdbbb393ad89d677a1741c4ecb466`. For each variant of the latter source, a single-threaded native debug executable exercised the production request types and counted Rust global allocator requests around mapping plus the selected operation. It black-boxed both envelopes and verified the mapped message and public peer, extension or user override where present. Values are totals for 1,024 mappings. Existing user context was initialized before measurement.

| Follow-up operation | Old entries / bytes | Deferred entries / bytes |
| --- | ---: | ---: |
| Take mapped request without inspecting extensions | 3,072 / 249,856 | 0 / 0 |
| Read TCP connect info | 3,072 / 249,856 | 3,072 / 249,856 |
| Take public parts, then read TCP connect info | 3,072 / 249,856 | 3,072 / 249,856 |
| Local request with no peer | 0 / 0 | 0 / 0 |
| Prepopulated user context, or explicit TCP override | 0 / 0 | 0 / 0 |

## Generated TCP listener before and after

Two small, opt-level 0 native servers used the actual generated `grpc.testing.TestService` Prost stub and its message types, a current-thread Tokio runtime and a single mounted service. The frozen native client used the same 1,024-byte requests/responses, eight warmups, full noise-body validation, arrival rate, capacity and CPU as the stock comparison. A synchronous global allocator counter around inbound `Request::map` scopes each generated adapter call. The same glibc hook as the stock comparison counted whole-server requests separately.

| Handler behavior | Before | Deferred |
| --- | ---: | ---: |
| Mapping scope, 104 calls including eight warmups, either handler | 312 entries / 25,376 bytes | 0 entries / 0 bytes |
| Whole-server slope, handler only takes the message | 10.23 entries / 12,668 bytes | 7.00 entries / 12,403 bytes |
| Whole-server slope, handler checks both TCP socket addresses | 10.36 entries / 12,683 bytes | 10.02 entries / 12,649 bytes |

All 512 measured calls and 64 warmups succeeded across these eight cells. The read-control handler compared both addresses to those recorded by the native request on every RPC. Whole-server slopes include one 96-minus-32 pair per path and therefore include setup variation. These debug listener and historical release-server counts have different binaries and server configurations. A shipping throughput, CPU or tail latency delta remains unmeasured.

## Reproduce

Use the shipping server build from [response channel depth](../grpc-response-channel-depth-20261207/README.md) and the warmed fixed client build from [load warmup](../grpc-load-warmup-20261207/README.md). The full endpoint SHA-256 hashes are in both raw gzip JSON files. The collector requires Linux x86-64, glibc, GNU binutils, GCC, taskset and an accessible logical CPU. Change `--cpu` on both passes if necessary.

```sh
cc -O2 -shared -fPIC profile.c -o profile.so
python3 collect.py --server "$SERVER" --client "$CLIENT" --hook "$PWD/profile.so" --out left.json.gz
python3 collect.py --reverse --server "$SERVER" --client "$CLIENT" --hook "$PWD/profile.so" --out right.json.gz
python3 report.py
```

The hook records successful malloc, calloc and realloc request sizes on the server between readiness and client exit. It excludes aligned allocation entry points and internal libc allocations that bypass those symbols. Realloc contributes the full requested new size. Recorded stacks are bounded to twelve frames, using executable-relative return locations matched to ELF symbol ranges. The archive contains every observed size, stack and count. Instrumentation changes execution time and the collector does not report latency or CPU.

For the mapping control, use separate disposable copies of the base and updated source and the same Rust toolchain (captured with Rust 1.100.0). In each copy, from its repository root, give the production library a private binary entry point so the probe can construct an inbound envelope. The captured build linked cached Cargo dependencies directly with rustc, no crate features, opt-level 0 and one CPU. The equivalent Cargo entry point is:

```sh
cat pbrs-grpc/src/lib.rs "$PACKET/map-count.rs" > pbrs-grpc/src/map_count_probe.rs
cat >> pbrs-grpc/Cargo.toml <<'TOML'

[[bin]]
name = "map-count-probe"
path = "src/map_count_probe.rs"
TOML
CARGO_BUILD_JOBS=1 taskset -c 4 cargo run --locked --offline -p pbrs-grpc --no-default-features --bin map-count-probe
```

In separate disposable base and candidate checkouts, use the native/Prost code generated by the [rpc-bench build](../grpc-response-channel-depth-20261207/README.md). `GENERATED` contains both `grpc.testing.rs` and `grpc/testing/test.pbrs_grpc.rs`. The captured generated source SHA-256 values are recorded alongside the endpoint identifiers in `public-tcp.json`. The following builds the instrumented listeners with Cargo. Captured listeners used equivalent cached dependencies linked directly by rustc at opt-level 0, with the Prost feature.

```sh
for TREE in "$BEFORE" "$AFTER"; do
  python3 "$PACKET/prepare-listener.py" --tree "$TREE" --generated "$GENERATED"
  CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$TREE/map-target" cargo build \
    --manifest-path "$TREE/pbrs-grpc/Cargo.toml" --locked --offline --no-default-features \
    --features prost --bin unary-map-listener
done
python3 tcp-screen.py --before "$BEFORE/map-target/debug/unary-map-listener" \
  --after "$AFTER/map-target/debug/unary-map-listener" --client "$CLIENT" \
  --hook "$PWD/profile.so" --out public-tcp.json
```
