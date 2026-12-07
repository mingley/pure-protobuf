# Four-reply server streams spend more copied bytes in dispatch than in the HTTP/2 writer

**Keep the boxed unary-request read used by native server streaming.** Removing its box reduced both allocated and copied bytes. It also made all three original-shape timing blocks slower, including their first-reply and completion p99. This is a rejected trial, with its one-line source change included for replay. [Native request read](../../../pbrs-grpc/src/server/rpc.rs) · [Original 0.80× Tonic result](../grpc-matched-endpoints-20261203/README.md)

## Stock native and Tonic

A single native client sent 4,096 measured RPCs plus eight warmups over one TCP connection per cell. Each request and each of its four responses contained 1,024 deterministic, fully checked bytes. Both release servers used the same binary, Prost schema, identity encoding and eight-slot producer channel. Three alternating pairs used a closed loop with eight in flight. Two Tokio workers per endpoint shared CPU 4 with the load generator. This placement differs from the original endpoint screen.

| Block | Native / Tonic RPC/s | Native / Tonic completion p99, µs | Native / Tonic first p99, µs | Native / Tonic server CPU per RPC, µs |
| --- | ---: | ---: | ---: | ---: |
| 1 | 26,112 / 26,714 | 684 / 592 | 677 / 583 | 19.28 / 19.88 |
| 2 | 26,451 / 24,621 | 628 / 778 | 620 / 743 | 18.27 / 21.79 |
| 3 | 28,187 / 25,353 | 521 / 903 | 518 / 797 | 16.90 / 20.85 |

Native/Tonic throughput ranged from 0.98× to 1.11× here. The [historical comparison](../grpc-matched-endpoints-20261203/README.md) found 0.80× with different source and CPU placement. All 24,576 measured calls in these six cells succeeded. The load client measures throughput and latency after warmup. Server CPU sums Linux thread scheduler runtime from immediately before the client starts until it exits, divided by measured calls plus warmups. Client process CPU and cgroup throttling are in the raw cells.

Separate 32- and 96-call runs attributed 18.14 native versus 42.23 Tonic intercepted allocation entries per additional call, requesting 23,830 versus 30,492 bytes. Separate socket traces each verified one accepted connection and eight warmups plus 32 completed streams. Native made 50 successful sendto and 40 writev calls (166,956 bytes). Tonic made 86 successful writev calls (166,941 bytes). Neither trace recorded a failed socket write.

## Which stage moves the bytes?

A glibc hook counted dynamic memcpy and memmove calls of at least 64 bytes by their actual executable return address. Four 1,009-byte responses yield 4,080 gRPC DATA bytes and match the earlier [writer experiment](../grpc-writer-availability-20261207/README.md). Each endpoint used fresh 32- and 96-call processes, each with eight warmups, a fixed native client and rate 128/s. Subtracting the two totals and dividing by 64 reduces common connection costs. Fully validated one- and sixteen-response controls are included. Inlined moves and libc-internal calls can bypass these dynamic symbols.

| Four-reply stock native allocation or copy site | Requested / copied bytes per additional call |
| --- | ---: |
| Generated method dispatch's boxed future, malloc then memcpy | 4,336 / 4,336 |
| Nested unary request-read future, malloc then memcpy | 3,936 / 3,936 |
| HTTP/2 writer copy of the whole DATA frame | 4,080 copied |
| Prost encoding the four response bodies | 4,036 copied |
| Application creation of the four response bodies | 4,036 copied |

The shipping image's return locations `0x79c94c` and `0x882ee3` resolve to service dispatch and the server-streaming future. Each calls malloc and then copies an equal-sized stack region into the pointer returned by malloc, exactly once per incremental RPC. In the four-reply cell the total intercepted bytes per RPC were 56,506 native and 51,093 Tonic. Native made fewer, larger calls (89 versus 155). Native's single, four- and sixteen-reply totals were 56,602, 56,506 and 56,231 bytes. A broad `Rpc::server_streaming` symbol including inlined helpers accounted for 19,544 bytes over 37 calls on the four-reply shape. These are byte counts. Establishing the CPU share of each call site requires cycle or time sampling.

## Current-source trial

Small native listeners built from `dc947413d2452968ac7ba366395cb272f5927753` used the real generated TestService Prost stub, benchmark handlers, native Router, reply producer and release-profile dependencies. The listener and native code used opt-level 2, 16 codegen units and no LTO with Rust 1.100.0. The base used the existing boxed read and the trial awaited that read directly. The relevant `server/rpc.rs` file was identical to the historical shipping server base. Both listeners used the current request-envelope implementation. Their binary hashes and the independent stock release hashes are in the archive.

With four 1,009-byte replies, the trial replaced one 4,336-byte and one 3,936-byte future allocation with a single **5,016-byte** allocation. The same changes appeared at the libc copy sites. Total server allocation slopes fell from 15.11 to 13.81 entries and 23,442 to 20,154 requested bytes per call. Intercepted copy slopes fell from 60,916 to 57,280 bytes. Both listeners sent exactly 164,556 socket bytes in 51 successful writes on one connection across 40 streams. A paced control with 10 ms between four replies completed eight measured calls per listener. First-reply p99 was 226 / 213 µs, while completion p99 was 33.76 / 33.77 ms.

| Four 1,024-byte replies | Stock / trial RPC/s | Stock / trial completion p99, µs | Stock / trial server CPU per RPC, µs |
| --- | ---: | ---: | ---: |
| 1 | 25,910 / 25,410 | 607 / 662 | 18.6 / 19.3 |
| 2 | 23,310 / 16,978 | 864 / 1,755 | 21.8 / 27.6 |
| 3 | 26,004 / 25,473 | 642 / 703 | 18.7 / 19.3 |

All 98,304 measured calls in the 24 native trial timing cells succeeded. Four 1,009-byte replies, sixteen 244-byte replies, and unary controls had mixed throughput and tail latency. The second original-shape block was particularly variable. Each endpoint ran on the same CPU and these short, closed-loop samples measure one topology. They provide no evidence for a production throughput change. The earlier [terminal-grant trial](../grpc-writer-availability-20261207/terminal-grant/README.md) and [same-payload writer trial](../grpc-data-chain-boundary-20261207/same-payload/README.md) remain separate.

A next CPU attribution can target the two now-identified malloc-to-memcpy call sites while keeping the existing future layouts and the sender on a separate core. Require reproducible server CPU and tail improvements on the original workload before changing dispatch. Smaller requested or copied byte counts alone did not predict either outcome.

## Replay

Run `python3 report.py` beside `samples.json.gz` to verify the successful populations and inspect per-cell metrics and symbolized copy sites. The archive retains the raw outcome histograms, socket bytes/errors, cgroup intervals, counts, symbols and exact binary hashes. Server/interceptor samples are observed on x86-64 glibc Linux. Builds require the locked Rust dependencies, protoc, a C compiler and binutils. Socket checks require strace. All endpoint commands use logical CPU 4.

Prepare separate base and trial checkouts of the current-source SHA named above. Build the native/Prost code generator through rpc-bench once and set `GENERATED` to the resulting directory containing both `grpc.testing.rs` and `grpc/testing/test.pbrs_grpc.rs`. The captured build linked cached, locked Cargo release dependencies directly with rustc. A portable Cargo replay with the same listener optimization is below. Set `PACKET` and `WORK` to absolute paths outside those checkouts.

```sh
git -C "$TRIAL" apply "$PACKET/inline-trial.patch"
for tree in "$BASE" "$TRIAL"; do
  python3 "$PACKET/prepare-listener.py" --tree "$tree" --generated "$GENERATED"
  CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$WORK/target" cargo rustc --release --locked --offline \
    --manifest-path "$tree/pbrs-grpc/Cargo.toml" --no-default-features --features prost \
    --bin dispatch-probe-listener -- -Copt-level=2 -Ccodegen-units=16 -Clto=off
  if [ "$tree" = "$BASE" ]; then name=stock; else name=inline; fi
  cp "$WORK/target/release/dispatch-probe-listener" "$WORK/$name"
done
```

Use the [frozen shipping server](../grpc-response-channel-depth-20261207/README.md) and [fixed warmup client](../grpc-load-warmup-20261207/README.md) for the independent stock comparison. `ALLOC` below points to the sibling [unary allocation packet](../grpc-unary-envelope-allocations-20261207/README.md). To gather timing and totals:

```sh
cd "$WORK"
ln -s "$RELEASE_SERVER" release-native
ln -s "$RELEASE_SERVER" release-tonic
export RPC_CLIENT="$WARM_CLIENT"
cc -O2 -shared -fPIC "$ALLOC/profile.c" -o profile.so
cc -O2 -shared -fPIC -fno-builtin -fno-tree-loop-distribute-patterns "$PACKET/copies.c" -ldl -o copies.so
for mode in reference reference-count reference-wire time count checks; do
  python3 "$PACKET/run-cells.py" "$mode"
done
```

Replay both size-qualified stock stage collections by extending the existing ELF-aware collector. The second patch changes the hook record layout to retain memcpy/memmove separately. Both instrumentation runs are separate from timing.

```sh
cp "$ALLOC/collect.py" "$WORK/collect.py"
cd "$WORK"
patch -p1 < "$PACKET/stream-collector.patch"
python3 collect.py --server "$RELEASE_SERVER" --client "$RPC_CLIENT" --hook "$PWD/profile.so" --out alloc.json.gz
patch -p1 < "$PACKET/copy-collector.patch"
python3 collect.py --server "$RELEASE_SERVER" --client "$RPC_CLIENT" --hook "$PWD/copies.so" --out copy-left.json.gz
objdump -d --start-address=0x79c900 --stop-address=0x79c960 "$RELEASE_SERVER"
objdump -d --start-address=0x882eb0 --stop-address=0x882ef5 "$RELEASE_SERVER"
```
