# Short gRPC server streams with a fixed response payload

With one native Prost client, the native server completed fewer four- and sixteen-reply RPCs per second than Tonic in all six paired blocks. At four replies, native also had higher p99 in all six. A single streamed reply gave mixed throughput results. Native incurred fewer server allocations per RPC for all three shapes. [Per-cell timing](timing.json) · [Allocation and context-switch counts](counts.json)

## Throughput and whole-stream latency

Each RPC sends a 1,024-byte request payload and returns 4,096 response payload bytes. All three shapes call `grpc.testing.TestService/StreamingOutputCall`, including the one-reply case. Splitting the response changes the request's repeated response-size parameters and the number of protobuf and gRPC envelopes. Wire bytes therefore vary slightly. The generated clients verify the number and length of replies and the final stream status. The zero-filled fixtures use length-only validation. [Native Prost service and client](../../../rpc-bench/src/native_prost.rs) · [Tonic service and client](../../../rpc-bench/src/main.rs)

| Response payloads | Completed RPC/s, native / Tonic | p99 µs, native / Tonic | Paired native/Tonic throughput, median [range] | Paired native/Tonic p99, median [range] |
|---|---:|---:|---:|---:|
| 1 × 4,096 B | 46,929 / 53,887 | 776 / 382 | 0.855 [0.773–1.251] | 1.736 [0.859–2.660] |
| 4 × 1,024 B | 44,346 / 51,687 | 693 / 380 | 0.902 [0.739–0.952] | 1.747 [1.202–3.314] |
| 16 × 256 B | 31,324 / 43,635 | 576 / 455 | 0.738 [0.496–0.878] | 1.215 [0.688–2.978] |

Absolute values are six per-server medians. Ratios pair servers within a block before taking the median, so they can differ from a ratio of the absolute columns. The p99 covers the complete stream at closed-loop concurrency eight. The relative p99 at sixteen replies crossed 1 in two blocks. The repeated throughput loss at sixteen points to work that grows with the number of response messages. One-reply latency and the four-reply loss also warrant examining response startup and completion. This screen does not establish how much each contributes.

## Server costs per completed RPC

| Responses | Server CPU µs, native / Tonic | Allocations, native / Tonic | Requested bytes, native / Tonic | Kernel context switches, native / Tonic | Write-family calls, native / Tonic | Of which writev, native / Tonic |
|---|---:|---:|---:|---:|---:|---:|
| 1 | 22.9 / 23.2 | 17.30 / 42.22 | 24,738 / 31,802 | 1.07 / 0.62 | 2.87 / 1.93 | 1.00 / 1.46 |
| 4 | 25.0 / 24.1 | 20.45 / 45.23 | 25,074 / 31,825 | 1.03 / 0.55 | 2.91 / 1.83 | 1.00 / 1.52 |
| 16 | 33.0 / 28.7 | 38.27 / 59.23 | 29,192 / 32,209 | 1.72 / 0.65 | 3.55 / 3.11 | 0.98 / 2.65 |

CPU is the server's user and system time during the client lifetime, from the uninstrumented timing runs at 100 clock ticks/second. It includes connection setup. Allocation and context-switch values are incremental slopes from fresh processes at 1,024 and 2,048 RPCs, measured twice with count and endpoint order reversed. Allocations include reallocations. Requested bytes measure allocator traffic. The kernel reports voluntary and involuntary context switches across all endpoint threads through `getrusage(RUSAGE_SELF)`. Tokio task wakes are a different event.

The syscall pass used the timing binary under `strace -D -f -c`, at 128 and 256 RPCs, twice. Write-family calls sum `write`, `writev`, `sendto`, `sendmsg` and `sendmmsg` including errors. These counts include all process descriptors and can include runtime notifications and logging. At four replies native issues more scalar writes and sends, despite fewer vectored writes. Tracing changes scheduling. Neither the call counts nor the process context-switch counts establish the cause of the latency difference. [Per-cell scoped syscall counts](syscalls.json)

### Which descriptors received four-reply writes?

A separate server-only trace followed the single accepted TCP connection and resolved the other file descriptors with `strace -f -yy`. The client ran untraced. Each entry is the incremental calls/RPC in two fresh-process 128/256-RPC blocks. [Categorized descriptor counts and digests](fd-writes.json)

| Destination and operation | Native, block 1 / 2 | Tonic, block 1 / 2 |
|---|---:|---:|
| Accepted TCP socket, sendto | 0.891 / 0.898 | 0 / 0 |
| Accepted TCP socket, writev | 0.992 / 0.984 | 1.055 / 2.383 |
| Eventfd, write | 0.875 / 0.867 | −0.008 / 1.633 |

Both servers made one scalar write to stdout at startup in every process. Every other scalar `write` went to an eventfd. Native also used `sendto` on its accepted connection. Those calls returned a per-cell average of 16–52 bytes each, while most response bytes went through `writev`. Tonic sent all its response bytes through `writev` in these runs. All observed write-family calls succeeded. The small negative Tonic eventfd slope comes from observing one fewer call in the larger independent process. Its variation across blocks prevents a stable cross-server ranking of accepted-socket writes or eventfd notifications.

The two native operations warrant separate investigation. A frame-boundary trace can identify which HTTP/2 frames account for the small TCP sends. An eventfd write records a kernel notification and does not identify a Tokio task or count its wakes. This diagnostic ran after the local timing window was released. Other project jobs were allowed to run, and no elapsed times were collected for comparison. Only descriptor categories, syscall names, counts, byte totals and digests of normalized completion-order records are retained. The temporary strace text used a zero string-print limit and was discarded.

### Which HTTP/2 frames did native send with sendto?

In four further native/native short traces, **216 of 227** accepted-socket `sendto` calls contained only complete response HEADERS frames. Of those, 123 carried only trailing HEADERS, 60 carried only initial HEADERS, and 33 combined headers from multiple responses. Eight other calls carried connection setup frames (SETTINGS and WINDOW_UPDATE), two combined DATA with HEADERS, and one 17-byte call remains unknown. [Frame counts and directional byte-stream digests](frames.json)

The native client made 32, 64, 64 and 32 four-reply calls. Both endpoints were traced in this diagnostic. The decoder reconstructed the server's directional byte stream from each successful write's actual return length, including all `writev` segments and short-write prefixes. It then parsed variable-length HTTP/2 frames from the beginning of that stream, independently checked byte order and content against client `recvfrom` results, and required initial HEADERS, DATA, and subsequent END_STREAM HEADERS for all 192 RPCs. All classified `sendto` ranges aligned with complete frames. A call can cover multiple frames. The decoder keeps partial overlap and mixed frame types separate.

Three full streams matched byte for byte. In the fourth, the server accepted 17 bytes beyond the client's last read, after every response completed. The published grouping leaves that suffix unknown. An initial exact-length check stopped on this teardown case before recording a matrix. The final run required complete response-frame readback and retained the entire four-cell matrix, including its unread suffix. The capture used synthetic traffic only. Temporary decoded headers, bodies and raw trace text were discarded; the output contains aggregates and SHA-256 digests. [Decoder](h2_frames.py)

The next kernel measurement can correlate when the native response drain queues its final DATA and trailers with the output writer's choice between flushing a standalone header buffer and writing headers alongside a ready body. Hold out a paced producer that sends its first reply, waits, and then sends its next reply. Record time to the first message and verify that the first reply, cancellation and terminal status make progress while the producer waits. The observed distribution identifies where to measure without assuming that delaying headers would improve production calls. [Server response drain](../../../pbrs-grpc/src/server/drain.rs) · [Native HTTP/2 FramedWrite::flush](../../../pbrs-grpc/src/h2_backend/codec/framed_write.rs)

Three public client/server regressions exercise these boundaries. A gated producer
delivers its first reply before the test releases the remaining two. Dropping a
client stream after its first reply wakes the waiting server producer. A closed
burst delivers its successful replies before the terminal ABORTED status and
custom trailer. These controls cover progress and ordering. Record first-reply
latency separately when benchmarking a writer change.
[Gated response producer](../../../pbrs-grpc/tests/serving.rs) ·
[Cancellation and terminal trailers](../../../pbrs-grpc/tests/sv09_streaming.rs)

## Reproduce

The measured clean source was commit `65e44a4872940dbf874f1c88cdbebe3e385cb036`, with native response scratch reservation sized to the producer capacity. The locked baseline uses Tonic 0.14.6, Hyper 1.11.0 and Prost 0.14.4. The binaries were built with Rust and Cargo 1.100.0. The local Linux 6.18.64 x86_64 host reported AMD EPYC 9V74, CPU affinity 0–4 and a four-CPU cgroup quota. The cgroup recorded zero throttled periods during timing. No other project builds ran in the timing window. The shared host, single run environment and short sample windows limit generalization. [Earlier unary and short-stream comparison](../grpc-matched-endpoints-20261203/README.md)

Each endpoint runs in its own process with two Tokio workers. The client dials one plaintext loopback HTTP/2 connection at concurrency eight and uses identity compression. Both service handlers spawn one producer with an eight-message queue. The harness matches HTTP/2 windows, frame settings and socket TCP_NODELAY across implementations. Timing uses 16,384 completed RPCs per cell with no warmup. Each shape occurs in every position twice across the six blocks, with server order reversed every block. All 84 main cells, eight descriptor-trace cells and four frame-trace cells completed their fixed RPC counts without RPC errors, timeouts or unfinished work.

Run from a checkout containing this evidence. Use the Rust toolchain and protoc 35.1 on PATH. Syscall collection requires Linux strace with permission to trace child processes. `summary.py` verifies the matrix, source, harness and build identities and summarizes the checked-in data without rerunning any benchmarks.

```sh
evidence="$PWD/docs/evidence/grpc-stream-shapes-20261203"
python3 "$evidence/summary.py"

pin=65e44a4872940dbf874f1c88cdbebe3e385cb036
work="$(mktemp -d)"
src="$work/source"
git worktree add --detach "$src" "$pin"
python3 "$src/scripts/build-rpc-bench.py" --source "$pin" --no-allocation-counts --output "$work/time-build"
python3 "$src/scripts/build-rpc-bench.py" --source "$pin" --output "$work/alloc-build"
python3 "$evidence/run.py" timing "$src" "$work/time-build" "$work/time"
python3 "$evidence/run.py" counts "$src" "$work/alloc-build" "$work/counts"
python3 "$evidence/run.py" syscalls "$src" "$work/time-build" "$work/syscalls"
python3 "$evidence/fd_writes.py" "$src" "$work/time-build" "$work/fd-writes.json"
python3 "$evidence/fd_writes.py" --frames "$src" "$work/time-build" "$work/frames.json"
python3 "$evidence/summary.py" --timing "$work/time/results.json" --counts "$work/counts/results.json" --syscalls "$work/syscalls/results.json" --fd-writes "$work/fd-writes.json" --frames "$work/frames.json"
```

The three `run.py` passes keep exact endpoint commands, results, and logs in their per-cell output directories. The standalone FD driver records the command construction, checks each child, and discards the temporary metrics and raw FD trace after aggregation. Its first launch stopped before running a client because this kernel does not expose the per-task `children` file. All eight measured cells used `ps --ppid` to identify the tracee. The checked-in JSON retains the ordered cell aggregates, binary and harness digests, tool versions, host limits and cgroup counters. The initial reducer used the same field name for the server role and its counters. The committed aggregates recover the role from each original cell's recorded endpoint pair, and the runner now emits the role under `server_transport`. No cells were rerun or dropped.
