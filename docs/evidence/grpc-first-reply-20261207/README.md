# First reply and complete stream at 500 offered RPCs/s

At 500 offered RPCs/s, first-reply p99 favored native in three of five pairs and Tonic in two. Across the five cells, native first-reply p99 ranged from 1.298 to 3.265 ms and Tonic from 1.524 to 2.949 ms. Scheduler lag was a large share of both schedule-relative latencies. This screen gives no consistent tail-latency ranking.

| Median of five cell results | Native server | Tonic server |
|---|---:|---:|
| Scheduled arrival to first reply, p50 / p99 (ms) | 1.566 / 2.711 | 0.939 / 2.530 |
| Scheduled arrival to stream completion, p50 / p99 (ms) | 1.570 / 2.718 | 0.942 / 2.717 |
| Generator scheduling lag, p50 / p99 (ms) | 1.448 / 2.061 | 0.790 / 1.380 |
| Dispatch to stream completion, p50 / p99 (ms) | 0.116 / 0.592 | 0.142 / 0.768 |
| Successful RPCs/s | 500.08 | 500.17 |
| Server / client CPU (s per cell) | 0.120 / 0.266 | 0.190 / 0.294 |

Each server pairing received 10,000 offers. In native’s first cell the client admission cap rejected six before dispatch, leaving 9,994 successful RPCs across the five cells. Tonic completed all 10,000. Every dispatched call produced one first-response sample and completed successfully, with zero timeouts or unfinished calls for either peer. Rejected offers have no stream latency. The native cell returned exit code 1 under the harness’s fixed-count success check. Its percentiles above cover its 1,994 completed calls.

An initial native-only attempt hit the same admission cap (2,000 offered, 1,997 successful, three rejected). The original capture script exited on the client’s nonzero status before saving the cell. We retained those counts here, changed the capture script to accept documented load failures with terminal accounting, then ran all five pairs from the beginning with identical endpoint arguments. No individual cells were retried.

One native generated Prost client called `grpc.testing.TestService/StreamingOutputCall` over one plaintext loopback TCP connection. Only the server changed. Each RPC sent a 1,024-byte payload and received a burst of four 1,024-byte payloads. Both handlers spawn a producer with an eight-message queue. Identity compression, fixed HTTP/2 windows, frame settings and TCP_NODELAY match. Both runs used Prost 0.14.4. The peer uses Tonic 0.14.6 and h2 0.4.19. Both paths check reply length, count and final status on the same client. The zero-filled bodies use length-only validation. [Matched client](../../../rpc-bench/src/native_prost.rs) · [Tonic service](../../../rpc-bench/src/main.rs) · [Transport settings](../../../rpc-bench/src/process.rs)

Each cell started a fresh client and server, each with two Tokio workers. The clock began after the client connected, with no warmup. The constant-rate generator offered one call every 2 ms, with a cap of eight in flight and 2,000 scheduled calls per cell. The five paired blocks ran native/Tonic, Tonic/native, native/Tonic, Tonic/native, native/Tonic. Samples within a cell share a runtime and TCP connection.

The first-reply and whole-stream clocks both start at the scheduled arrival. The first stops when the native client receives the first decoded message, before payload validation. It records that timestamp after the first payload passes validation. The second stops after the client consumes the whole stream and checks the count and final status. Opt-in collection adds a timestamp and sample insertion on the first reply, equally for both servers. Dispatch-to-completion excludes generator lag. The returned distributions summarize these clocks independently, so subtracting their percentiles does not give a per-call streaming interval. [Load generator](../../../rpc-bench/src/load.rs)

Both endpoints shared a Linux 6.18.64 x86-64 host, AMD EPYC 9V74, five visible logical CPUs and a four-CPU cgroup quota. No CPU pinning, network emulation, tracing or counting allocator. Client CPU is process-lifetime user plus system time including startup and reporting. Server CPU is the change in process user plus system time while the client ran, at 100 ticks/s. CPU values are descriptive at this load. These measurements cover a constant offered rate and a burst-ready producer. Saturation throughput and paced producer time-to-first have separate controls. [Earlier closed-loop stream shape and wire observations](../grpc-stream-shapes-20261203/README.md) · [Paced first-reply liveness test](../../../rpc-bench/src/main.rs)

## Replay

Use a full, clean checkout of the frozen benchmark source, with Rust 1.100.0 and protoc 35.1 on PATH. The replay script can be invoked from a later evidence checkout. Build output and result paths must be outside the source checkout. The frozen build verifier checks source tree, lockfiles, reported Cargo features, logs and executable hash. Build paths can change binary hashes between hosts.

```bash
source_sha=9b3b3377510308e7a9838d18788765a36aaaaf6b
source_dir=/tmp/pbrs-first-source
build_dir=/tmp/pbrs-first-build
git worktree add --detach "$source_dir" "$source_sha"
python3 "$source_dir/scripts/build-rpc-bench.py" --source "$source_sha" --output "$build_dir" --no-allocation-counts
python3 docs/evidence/grpc-first-reply-20261207/screen.py "$source_dir" "$build_dir" /tmp/pbrs-first-replay.json
```

[Recorded build identity, CPU counters, terminal counts and per-cell percentiles](cells.json) · [Exact endpoint arguments and capture driver](screen.py)
