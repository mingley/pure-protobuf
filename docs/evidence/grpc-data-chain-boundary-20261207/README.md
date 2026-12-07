# Native gRPC server writes at the 4 KiB DATA boundary

Adding one byte to each of four replies changed how the native server wrote the final status. With 1,012-byte reply bodies, 90 of 96 trailing HEADERS frames shared an accepted-socket write with DATA from the same RPC. At 1,013 bytes, 3 of 96 shared a write. Tonic shared zero in both cases. This identifies a framing difference behind the [earlier short-stream profiles](../grpc-stream-shapes-20261203/README.md). The trace does not measure delivery latency, throughput or a speedup.

| Replies × body bytes | DATA payload if all replies batch | Native trailers sharing a write with same-stream DATA | Tonic |
|---|---:|---:|---:|
| 4 × 1,012 | 4,092 B | 90/96 | 0/96 |
| 4 × 1,013 | 4,096 B | 3/96 | 0/96 |
| 16 × 244 | 4,080 B | 14/96 | 0/96 |
| 16 × 245 | 4,096 B | 5/96 | 0/96 |

For these payload sizes the nested Prost message adds six bytes and the gRPC envelope adds five per reply. The native HTTP/2 writer copies DATA smaller than 4,096 bytes into its output buffer. At or above 4,096 it holds the DATA body separately. A pending body prevents the encoder from accepting another frame until the body flushes. Tonic's locked h2 0.4.19 chains at 256 bytes on vectored transports. The receive and send windows, server-stream method, 1,024-byte request body, native Prost client, one loopback TCP connection and eight closed-loop workers match across the four shapes. [Native output writer](../../../pbrs-grpc/src/h2_backend/codec/framed_write.rs) · [Pinned upstream writer](https://docs.rs/h2/0.4.19/src/h2/codec/framed_write.rs.html)

At sixteen replies, a short native frame stays eligible for a copied write, but its trailers often arrive in another write. Tonic sent two DATA frames per stream in both sixteen-reply shapes. At four replies Tonic sent one. Sharing a write also requires that the trailer is available to the writer. The observed transition alone does not establish that copying more DATA improves performance.

For 16 × 244 bytes, 95 of 96 native RPCs put the entire 4,080-byte response in one DATA frame. All 97 DATA frames were below the native 4,096-byte chaining threshold. Only 14 RPCs shared a write with trailers, so at least 81 complete single-frame responses sent trailers separately. For 4 × 1,012 bytes the corresponding counts were 94 full responses and 90 shared writes. The replay prints both the frame counts and the lower bound from the original cells. [Captured frame lengths and trailer writes](cells.json)

At 256 offered RPC/s, increasing each of four replies from 1,012 to 1,013 bytes split the trailer from the last DATA write in all 32 native streams. Completion p99 moved in opposite directions across the two pairs that completed every call. [Warmed runs with CPU, allocations, tails and admission losses](warmed-load/README.md)

## Capture and scope

The measured binaries are the uninstrumented release build of `65e44a4872940dbf874f1c88cdbebe3e385cb036`. The response drain and native HTTP/2 writer sources match the documentation base `9b3b3377510308e7a9838d18788765a36aaaaf6b`. We ran 32 and 64 successful RPCs per endpoint/shape, reversing size and server order for the second block. The denominator counts RPCs from both blocks.

For each cell the driver identifies one accepted connection and reconstructs the server-to-client byte stream from successful socket writes, including partial writes and every `writev` segment. It checks all client-received bytes against this stream before decoding response frame boundaries. A trailer qualifies only if one write contains the entire END_STREAM HEADERS frame following DATA and overlaps DATA for **its own HTTP/2 stream ID**. Five cells had 17 unread bytes after all responses, with no trailer in that suffix. The checked-in per-cell records retain the binary, lockfile and directional byte hashes, observed DATA sizes, and trailer counts. Raw synthetic trace text is discarded. A replay can vary with scheduling and HPACK history. [Verified cell aggregates](cells.json)

An earlier exploration measured 95/96 versus 1/96 native same-stream writes across the four-reply boundary, and 14/96 versus 3/96 across the sixteen-reply boundary. Both Tonic controls were zero throughout. A preliminary attempt stopped at an undecodable vectored-write record before running its full matrix. The independent recorded replay completed all 16 cells. [Exploratory aggregates](exploratory.json)

## Reproduce on Linux

Use Rust/Cargo 1.100.0, protoc 35.1 and strace with permission to trace child processes. From a checkout containing this packet:

```sh
packet="$PWD/docs/evidence/grpc-data-chain-boundary-20261207"
python3 "$packet/screen.py" --check "$packet/cells.json"

pin=65e44a4872940dbf874f1c88cdbebe3e385cb036
work="$(mktemp -d)"
git worktree add --detach "$work/source" "$pin"
python3 "$work/source/scripts/build-rpc-bench.py" --source "$pin" --no-allocation-counts --output "$work/build"
python3 "$packet/screen.py" --source "$work/source" --build "$work/build" --output "$work/replay.json"
```

A follow-up held each response at 4,080 DATA bytes. All 384 burst calls already had their trailers queued. On sixteen replies at concurrency eight, 55 of 96 calls had room for the trailer but another stream ran and a write occurred before it. Giving that trailer scheduling priority increased first-reply p99 and server CPU per RPC across four paired runs. Total socket writes rose from 141 to 142. [Clean endpoints and wire comparison](../grpc-writer-availability-20261207/terminal-grant/README.md). [Writer trace and replay](../grpc-writer-availability-20261207/README.md) · [Paced first-reply results](../grpc-paced-replies-20261207/README.md)

The [same-payload experiment](same-payload/README.md) holds all four replies
fixed and changes the copy decision in one binary. It includes first-reply
and completion p99, CPU, allocation costs and a Tonic reference.
