# Producer channel depth on native and Tonic gRPC servers

Set the same `--response-channel-depth` on both servers when comparing server-streaming performance. With sixteen replies, a deeper queue nearly eliminated producer waits on both servers. It also changed Tonic's DATA framing and native's trailer writes. The two confirmation blocks disagreed on throughput and tail latency. Keep the benchmark default of eight.

## Matched workload

One native Prost client on logical CPU 0 called either the native or Tonic Prost server on logical CPU 1 over plaintext loopback TCP. Each process ran two Tokio workers on its assigned CPU. All cells used full seed-7 noise-body validation, identity encoding and 1,024-byte request bodies. Four 1,009-byte reply bodies or sixteen 244-byte bodies each produce 4,080 gRPC-framed HTTP/2 DATA payload bytes per successful stream. Depth is the number of application replies that can queue per stream. Both servers printed the actual selected capacity in `READY`.

The uninstrumented benchmark used fresh processes for each cell. The harness waited for server readiness and the client connected before starting the load timer. It reused that one connection throughout the cell. There was no untimed application-RPC warm-up or discarded first call. Each C8 cell completed 16,384 closed-loop RPCs with at most eight in flight. First-response latency runs from dispatch to first decoded reply, before payload verification. Only validated first samples are published. Completion includes all decoded replies, checks and final status. Server CPU uses the sum of three stable threads' scheduler runtime from Linux `/proc` during the client process lifetime. Client CPU uses process resource usage and includes startup. Both CPU measures use successful RPCs as the denominator.

## Confirmation at equal depths

These are the two reverse-order blocks from 18:16:32.536–18:16:41.112 UTC on December 7. No other known task used the two endpoint CPUs. The shared cgroup permitted four CPUs of execution and reported zero throttling. The short local cells still varied by block. Each pair of values below gives **native server / Tonic server** on the same fixed native client and depth.

| Replies | Depth | Block | Completed RPC/s | First p99 µs | Completion p99 µs | Server CPU µs/RPC | Client CPU µs/RPC |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 4 | 8 | 1 | 40,938 / 40,455 | 816 / 621 | 835 / 632 | 20.78 / 23.82 | 22.30 / 18.90 |
| 4 | 8 | 2 | 46,005 / 35,286 | 462 / 603 | 496 / 611 | 17.31 / 26.78 | 19.75 / 24.24 |
| 4 | 16 | 1 | 25,407 / 37,180 | 1,425 / 839 | 1,438 / 844 | 32.62 / 24.73 | 34.06 / 22.34 |
| 4 | 16 | 2 | 48,745 / 31,162 | 388 / 685 | 397 / 702 | 18.30 / 31.53 | 19.15 / 22.92 |
| 16 | 8 | 1 | 31,855 / 28,773 | 596 / 657 | 615 / 812 | 23.70 / 32.96 | 22.70 / 26.65 |
| 16 | 8 | 2 | 35,057 / 19,192 | 515 / 1,080 | 535 / 1,213 | 20.68 / 48.27 | 20.06 / 42.82 |
| 16 | 16 | 1 | 28,361 / 25,733 | 802 / 944 | 821 / 958 | 31.41 / 36.87 | 30.64 / 30.02 |
| 16 | 16 | 2 | 43,680 / 29,488 | 446 / 708 | 464 / 741 | 20.92 / 32.06 | 20.57 / 27.74 |

All 262,144 confirmation RPCs completed with one first-response sample apiece, full contents and reply counts validated, and zero failures or unfinished calls. Native's sixteen-reply rate at equal depth was 1.11× and 1.83× Tonic at depth eight, and 1.10× and 1.48× at depth sixteen. At four replies and depth sixteen, native crossed from slower to faster between blocks. For sixteen replies, raising native depth changed throughput by −11.0% and +24.6%, first p99 by +34.6% and −13.4%, completion p99 by +33.5% and −13.2%, and server CPU per RPC by +32.5% and +1.2%. These results do not establish a 2× server advantage or support changing the default.

The earlier four-block capture contains 524,288 C8 successes and four paced C1 successes. Another task used both endpoint CPUs from 18:07:52.089 to 18:08:28.198 to compile, then from 18:08:28.326 to 18:08:38.042 to verify a peer. The capture ran 18:08:17.198–18:08:47.481. Combining the client-recorded durations with the total unassigned overhead of 0.779 seconds places all of block one inside the competing workload and shows that every shape/peer pair in block two could overlap. Blocks three and four started after the competing work. The packet retains all four as exploratory. The four final paced calls waited 50 ms between replies, delivered the first in 0.283–0.316 ms and completed in 153.1–154.2 ms.

## Producer, allocation and wire observations

A separate binary counted distinct send futures that returned `Pending` at least once, all pending polls and allocator requests. Two reversed blocks of 128 and 256 RPCs per cell completed 3,072 calls. The same producer send future is polled by an evidence-only wrapper. Both the client and server use the existing benchmark counting allocator. Server allocation counters span snapshots after startup and after client exit, including connection setup, completed teardown work and reporting overhead. Client totals cover its process since main. These are requested bytes and successful allocation/reallocation operations. Live memory and peak RSS were unmeasured.

In a third run, the writer verifier checked the actual bytes observed by the client against the server's sent bytes, decoded all frames and required exactly 4,080 DATA bytes per stream. This completed 768 calls in two reversed 32- and 64-call blocks. Every trailing HEADERS frame fit wholly inside a peer-verified server write. Writes include control traffic. Each table cell gives depth **8 → 16**. Pending sends aggregate 384 RPCs per depth. Allocations and bytes are medians of per-RPC values from the two counted blocks. Each wire column aggregates 96 streams per depth.

| Server | Replies | Pending sends | Server alloc/RPC | Server bytes/RPC | DATA frames | Socket writes | Trailers sharing a write with own DATA |
|---|---:|---:|---:|---:|---:|---:|---:|
| Native | 4 | 0 → 0 | 20.86 → 20.83 | 26,021 → 26,659 | 96 → 96 | 118 → 109 | 94 → 90 |
| Native | 16 | 384 → 2 | 39.04 → 36.97 | 29,558 → 30,226 | 96 → 96 | 138 → 115 | 4 → 95 |
| Tonic | 4 | 0 → 0 | 45.67 → 45.65 | 32,509 → 32,455 | 96 → 96 | 168 → 186 | 0 → 0 |
| Tonic | 16 | 385 → 0 | 59.66 → 59.71 | 32,669 → 32,889 | 193 → 96 | 276 → 166 | 0 → 0 |

For sixteen replies, the probe observed 6,144 sends per server and depth. Native depth sixteen reduced allocation count in both blocks while increasing requested bytes in both. Tonic changed its framing while native already used one DATA frame per stream at both depths. Compare transport changes with application depth pinned and report latency, per-endpoint CPU and allocation bytes alongside syscall counts.

## Replay

Use Linux with CPUs 0 and 1, Python 3, `taskset`, `strace`, protoc, Rust 1.100.0 and the repository's locked dependencies. Set `PACKET` to the absolute path of this evidence directory **outside** a disposable checkout. In that checkout reconstruct the exact measured source, the base runtime plus just the later benchmark-depth commit. The replay scripts build their subprocess arguments explicitly, including `--codec=prost` at both ends. Run the build and screens sequentially.

```sh
git switch --detach e756bdd1db8279024507901708d4dd288c5f18c7
git diff f35976d20d1458a6b61b4c56af8bd28d0c1bc52f^ f35976d20d1458a6b61b4c56af8bd28d0c1bc52f -- rpc-bench | git apply -
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target-channel-depth"
mkdir -p "$CARGO_TARGET_DIR/results"
cargo build --locked --offline --release --no-default-features --manifest-path rpc-bench/Cargo.toml
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$CARGO_TARGET_DIR/shipping"
python3 "$PACKET/check_cli.py" "$CARGO_TARGET_DIR/shipping"
for mode in timing confirmation; do
  python3 "$PACKET/screen.py" "$mode" --binary "$CARGO_TARGET_DIR/shipping" --out "$CARGO_TARGET_DIR/results/$mode.json.gz"
done
python3 "$PACKET/wire.py" --repo "$PWD" --binary "$CARGO_TARGET_DIR/shipping" --out "$CARGO_TARGET_DIR/results/wire.json.gz"
git apply "$PACKET/count-producer-polls.patch"
cargo build --locked --offline --release --no-default-features --features allocation-counts --manifest-path rpc-bench/Cargo.toml
python3 "$PACKET/screen.py" counts --binary "$CARGO_TARGET_DIR/release/rpc-bench" --out "$CARGO_TARGET_DIR/results/counts.json.gz"
cp "$PACKET/screen.py" "$PACKET/report.py" "$CARGO_TARGET_DIR/results/"
python3 "$CARGO_TARGET_DIR/results/report.py"
```

Run `python3 report.py` in the saved packet for the archived results. The four gzip JSON files retain each cell and its outcome counts. The wire checker accepts whitespace before a resumed `writev` syscall's closing parenthesis while preserving its byte and peer checks. The recorded shipping binary had SHA-256 `358c388389cc33c699ae4cb6b34039b1e17f580c9f7d6107dd97c7ffe1462a44`. The counting binary had SHA-256 `367183d25563317a91941980b8b7331e0c6f3d2742efc2ee1198bdecbc2c0154`.
