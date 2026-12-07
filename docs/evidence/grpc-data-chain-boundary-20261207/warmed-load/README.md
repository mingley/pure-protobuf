# Four-reply DATA boundary on a warmed gRPC connection

Keep the native 4,096-byte DATA copy/chain threshold. On the measured native server, increasing each application reply from 1,012 to 1,013 bytes added one socket write per stream. Completion p99 moved in opposite directions across the two complete low-rate pairs. The allocation and CPU observations do not establish a performance benefit from changing the threshold. This narrows the investigation of the four-reply native/Tonic gap. [Earlier boundary trace](../README.md) · [Server-stream shape comparison](../../grpc-stream-shapes-20261203/README.md)

Each stream returns four equal protobuf replies. Length prefixes and protobuf fields turn 1,012/1,013/1,014-byte bodies into 4,092/4,096/4,100 total gRPC-framed DATA bytes. In every complete low-rate trace both servers emitted exactly one DATA frame per stream. The client validated the full noise body of every successful reply. A separate trace compared the HTTP/2 bytes written by the server to bytes read by the client. Sharing means the entire END_STREAM HEADERS and at least part of its own DATA occupy the same socket write. Total writes include connection and control traffic.

| Server | Reply body bytes | Streams sharing trailers with own DATA (out of 32) | Total socket writes | Completion p99 at 128 offered calls, blocks 1 / 2 / 3 (ms) |
|---|---:|---:|---:|---|
| Native | 1,012 | 32 | 67 | 2.296 / 2.051 / 2.122 |
| Native | 1,013 | 0 | 99 | 2.095 / 2.094 / 43.210* |
| Native | 1,014 | 0 | 99 | 2.284 / 22.988 / 2.074 |
| Tonic | 1,012 | 0 | 82 | 2.083 / 2.068 / 2.122 |
| Tonic | 1,013 | 0 | 83 | 2.082 / 2.170 / 2.758 |
| Tonic | 1,014 | 0 | 82 | 3.370 / 2.032 / 2.033 |

\* At 256 offered RPC/s, native admitted 124/128 on this run. Its first-reply, post-dispatch service and scheduler-lag p99 were 43.208, 42.520 and 2.031 ms. Each metric uses its own distribution. The admitted RPCs supplied all reported first-response and completion samples. At 1,014 bytes another native cell admitted all 128 and still observed 22.988 ms completion p99. Each table row uses different processes for traced writes and untraced timing.

| Offered RPC/s | Measurement | Cells completing every offered call | Offered | Successful | Admission rejections |
|---:|---|---:|---:|---:|---:|
| 2,048 | Timing | 26/36 | 27,648 | 26,710 | 938 |
| 2,048 | Counted | 21/24 | 4,608 | 4,547 | 61 |
| 2,048 | Wire | 4/6 | 144 | 140 | 4 |
| 256 | Timing | 35/36 | 3,456 | 3,452 | 4 |
| 256 | Counted | 19/24 | 4,608 | 4,587 | 21 |
| 256 | Wire | 6/6 | 144 | 144 | 0 |

The 256/s screen followed the admission losses at 2,048/s. Both populations are supplied. Every dispatched call completed successfully and supplied a first-response sample. The client ran 32 additional same-connection, sequential, fully checked application warmups per timing/counting cell and eight per wire cell. Its measured-call outcomes and latencies exclude warmups. Each complete low-rate wire trace covers eight warmups plus 24 measured calls. The offered schedule, single-connection cap of eight and these short measurement windows preclude ranking saturation throughput.

## Cost per additional completed RPC

Server thread CPU came from Linux schedstat across the lifetime of each client process. Client CPU came from process resource usage. A separate server binary counted requested allocations and bytes between snapshots around the same client lifetime. These totals include startup of the client, setup traffic, warmups and measurement. For each complete N/2N pair, subtract the N total from the 2N total and divide by the additional N calls. The allocator counts requested server memory traffic. Retained memory and client allocation traffic are unmeasured.

At 256/s, the two counted native pairs yielded 19.26 and 18.97 allocations/RPC at 1,012 bytes, then 19.00 and 19.03 at 1,013. Requested bytes/RPC were 24,534 and 24,471, then 24,480 and 24,481. Low-rate native server CPU estimates at 1,012 bytes were −97, −229 and +37 µs/RPC, and +45 and +19 at 1,013. Independent short processes produced enough variation to reverse the sign of the CPU estimate. The report prints measured first, service, scheduling and completion p99 for every 2N cell, every rejection and all complete matched CPU and allocator pairs for each transport and size.

Further work would need a same-payload A/B at 1,013 bytes, with longer warmed windows and per-phase server CPU, first/completion tails and admission accounting across repeated blocks. A trial would need to isolate the copy/chain choice. The same threshold also sets minimum encoder buffer capacity at construction, so moving the constant alone changes both. Keep the adjacent body sizes, paced-first-delivery and cancellation as controls before considering a transport change. [Writer at the inspected revision](https://github.com/mingley/pure-protobuf/blob/c952272e4878541027c279e0a6845b0cd8f5083b/pbrs-grpc/src/h2_backend/codec/framed_write.rs#L75-L116)

## Reproduce

The retained release server uses source `e756bdd1db8279024507901708d4dd288c5f18c7` and the benchmark-depth change `f35976d2`. Its counted build additionally carries the producer-poll probe. Both endpoints used Prost 0.14.4 and identity encoding. Tonic used 0.14.6 and h2 0.4.19. The fixed native client uses source `ed631498399144cceff581e0c3112f9faa493771` with the warmup benchmark from `63fec0e4`. It was built with release dependencies and opt-level 1 for the benchmark executable. The native writer file and benchmark Cargo.lock have identical Git blobs in the server base and inspected `c952272`. Other source files have changed since these binaries were built. This is a historical matched probe. [Exact server and counted build commands](../../grpc-response-channel-depth-20261207/README.md#replay) · [Exact client build commands](../../grpc-load-warmup-20261207/README.md#reproduce)

Use Linux, Python 3, strace, taskset, CPUs 2 and 4 and the three builds linked above. Each role had two Tokio worker threads sharing its assigned CPU. The host was an AMD EPYC 9V74, with a four-CPU cgroup quota shared across five available logical CPUs. The kernel recorded zero cgroup throttled microseconds during all 72 timing cells. The timestamps and full outcome counters are included in the six gzip JSON files. Each cell opened a fresh server and one warmed session, fixed the client to native on CPU 2, fixed the server on CPU 4, forced Prost on both ends, sent 1,024-byte seeded noise requests and selected response channel depth eight. Timing used the shipping server. Independent allocator and strace runs did not contribute any latency samples.

From the checkout root, the first command below verifies the stored endpoint hashes, denominators and complete counters without running any RPC. To repeat the loopback experiment, set the three binary paths from those linked builds and run the remaining commands. The timing screen rotates body sizes and alternates server and call-count order over three blocks. Two counting blocks use 128/256 calls. At 2,048/s, timing uses 512/1,024, and at 256/s it uses 64/128.

```sh
packet=docs/evidence/grpc-data-chain-boundary-20261207/warmed-load
python3 -B "$packet/report.py"
result=$(mktemp -d)
for rate in 2048 256; do
  prefix=""
  if [ "$rate" = 256 ]; then prefix=low-; fi
  for mode in timing counts wire; do
    python3 -B "$packet/screen.py" "$mode" --repo "$PWD" --client "$CLIENT" \
      --server "$SERVER" --counted "$COUNTED" --rate "$rate" --output "$result/$prefix$mode.json.gz"
  done
done
python3 -B "$packet/report.py" --results "$result" --rebuilt
```
