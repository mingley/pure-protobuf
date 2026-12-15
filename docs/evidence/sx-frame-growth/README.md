# Why we kept the HTTP/2 receive buffer unchanged

**RX-13 · December 15, 2026 · Local dev-loop · [Base `7f04d1d`](https://github.com/mingley/pure-protobuf/commit/7f04d1d957cfe4df80361c568a990251754db6de) · [Rejected patch](trial.patch)**

Reclaiming space before returning a full frame eliminated the extra
allocation site in the [54-byte stream case](../sx-server/README.md#why-did-a-54-byte-echo-request-128-bytes).
The prototype requested **59 bytes per exchange** with one plaintext
request in flight, down from **126**. Yet throughput fell by **4.8–11.8%**
across four workloads. CPU time per exchange and p99 rose in all four.
The allocation counts were unchanged at the reported precision.
Keep the current decoder. A future experiment should measure copies and
instructions before moving any bytes on the frame handoff path.

## Streaming results

Each pair gives **[baseline](baseline.jsonl) / [prototype](candidate.jsonl)**.
Both used pbrs-grpc and the same SX load generator. Rates count verified
bidirectional message exchanges. Each time metric is the median of three
runs taken independently for that column. CPU and peak RSS cover the
server. Requested bytes and allocations come from a separate run.

| Mode | In flight | B/exchange | Allocations | Exchanges/s | CPU µs | p50 µs | p99 µs | Peak KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c | 1 | 126 / 59 | 1.0 / 1.0 | 30,236 / 28,679 | 15.047 / 15.465 | 28.4 / 28.1 | 72.6 / 100.0 | 2,920 / 2,732 |
| h2c | 128 | 132 / 120 | 1.0 / 1.0 | 385,681 / 357,403 | 2.426 / 2.784 | 311.0 / 298.0 | 724.5 / 1,980.4 | 6,720 / 6,488 |
| tls | 1 | 284 / 217 | 3.0 / 3.0 | 30,417 / 26,824 | 16.225 / 17.851 | 31.0 / 31.0 | 79.3 / 116.7 | 4,304 / 4,124 |
| tls | 128 | 271 / 261 | 1.25 / 1.25 | 371,075 / 353,252 | 2.623 / 2.83 | 342.0 / 331.8 | 564.2 / 1,142.8 | 8,860 / 7,996 |

The 24 timing windows completed **9,059,227** exchanges with zero reported
errors. We used the [same shared four-CPU host and fixture](../sx-server/README.md),
one server CPU, one second warmup and two seconds per window.
The prototype ran first in repeats one and three. The baseline ran
first in repeat two and in the allocation pass. The CPU throttle
counter stayed flat. The short windows and shared host limit precision.
These runs screen this patch and do not enter the SX rankings.

One prototype TLS allocation window ran for 2.073 seconds. A separate
two-second check in reverse order recorded [217 bytes for the prototype](candidate-recheck.jsonl)
and [287 for the baseline](baseline-recheck.jsonl). Both counted three
allocations per exchange. The table retains the original pair.

## Why 54 bytes matter

The Small message carries five bytes of gRPC framing and nine more for
HTTP/2. Exactly 1,024 of these 68-byte frames fit in the 68 KiB read
buffer. When the last frame still references the storage, the next poll
can allocate a new buffer just to make one byte available.

A release rebuild with line information pinpointed the request.
The 54-byte run recorded 12 requests for 1,203,912 bytes on this stack.
Neither 53 nor 55 bytes produced a request there. The three runs with
line information were separate from the [original heap profiles](../sx-server/README.md#why-did-a-54-byte-echo-request-128-bytes).

```text
pbrs-grpc  src/h2_backend/proto/connection.rs:417
           src/h2_backend/codec/mod.rs:193
           src/h2_backend/codec/framed_read.rs:493
tokio-util src/codec/framed_read.rs:175
           src/codec/framed_impl.rs:220  state.buffer.reserve(1)
bytes      src/bytes_mut.rs:626
```

The [prototype](trial.patch) asks `BytesMut::try_reclaim(1)` for space
before splitting off the final frame when it fills the remaining capacity.
This can move the last frame to the front if the buffer is uniquely held.
It leaves shared storage alone. The change keeps the initial capacity
and frame limits intact.

The [decoder probe](ownership.rs) fed 30,000 frames per combination of
width and starting offset. With 68-byte frames the original decoder handed
off a frame with zero spare capacity 15 times at **each** offset
(0, 1, 2, 3, 9, 128 and 133 bytes). The prototype recorded zero.
At 67 and 69 bytes both recorded zero. At 64 and 128 bytes the
prototype also avoided full handoffs. The probe checks preserved
slices, partial headers and bodies, 128 stream IDs in one read and
payloads up to 16,384 bytes. It counts handoffs. The allocation pass measures allocator calls.

## Reproduce

Start with the [server setup](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-servers)
including the upstream binaries, environment variables and the pinned SX
checkout. Use two disposable copies of pure-protobuf at `7f04d1d`.
Save this directory's absolute path in `d` before switching copies.
In the second copy only, run `git apply "$d/trial.patch"`.
For each copy, set `GRPC_BENCH_ROOT` to a separate directory containing
the identical load generator, allocation counter and test TLS fixture.

```sh
s=bench/sx/server
cargo build --locked --release --manifest-path "$s/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/server-pbrs" "$GRPC_BENCH_ROOT/bin/"
export CORES=1 IMPLS=pbrs CLIENTS=loadgen KINDS=stream LOADS="pingpong saturated"
export TRANSPORTS="h2c tls" CONNS=16 DEPTH=8 LOADGEN_THREADS=4 LOADGEN_CPUS=1-3
export WARMUP=1 MEASURE=2 ALLOC_MEASURE=2
PASSES=alloc REPS=1 bash "$s/run.sh" "$GRPC_BENCH_ROOT/alloc.jsonl"
```

For each timing repeat set `rep` to 1, 2 or 3. Alternate the two copies
in the order above. The wrapper validates individual rows. The full
SX reporter expects longer windows and Tonic rows.

```sh
PASSES=time REPS="$rep" bash "$s/run.sh" "$GRPC_BENCH_ROOT/time-$rep.jsonl"
```

For allocation stacks we rebuilt only the baseline with
`--config 'profile.release.package.pbrs-grpc.debug = "line-tables-only"'`
and `--config 'profile.release.package.server-pbrs.debug = "line-tables-only"'`
added to the Cargo command. Use [profile.sh](../sx-server/profile.sh)
on that binary and the ordinary prototype build. Open the
[baseline](baseline-54.dhat.gz) and [prototype](candidate-54.dhat.gz)
captures in the Valgrind DHAT viewer after decompressing them.
The executable paths omit the temporary build directory. The prototype
still allocated one outgoing frame per exchange. No connection buffer
growth appeared on the stack at 53, 54 or 55 bytes in that run.

Run the probe last in each disposable copy. The append installs test
code in the private module so it can call the actual decoder.

```sh
cat "$d/ownership.rs" >> pbrs-grpc/src/h2_backend/codec/framed_read.rs
cargo test --locked -p pbrs-grpc --lib rx13:: -- --nocapture --test-threads=1
```

The prototype passed all 1,005 library, RPC, gap, hostile and message
size tests in serial and parallel reruns. The first parallel run timed
out at `client/pool.rs:2957` waiting for a unary retry attempt to finish.
That test passed three isolated reruns. Its timeout remains unexplained.
We stopped before the full cross-language suite because the prototype
missed the performance target. The production decoder remains unchanged.
