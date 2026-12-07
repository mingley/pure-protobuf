# What used the server's writes and user CPU?

At eight concurrent streams with sixteen replies, clean native and the experimental terminal grant each made **139 successful server socket writes for 96 calls** in this replay. The grant eliminated ten trailer-only writes. It also increased DATA-bearing writes from 29 to 38, while both binaries still emitted 96 initial-HEADERS-only writes. That trade explains why more trailers sharing their own stream's final DATA did not lower the write total. The [independent untraced trial](../terminal-grant/README.md) measured a first-reply and completion p99 regression for the grant.

## What the client actually received

One native client on logical CPU 0 used one loopback TCP connection to a server on CPU 1, with two Tokio workers per process. All 1,152 calls decoded and verified their first reply, every full response body, expected count and terminal status. The two reverse-order blocks ran 32 and 64 calls per combination, with identity encoding, Prost, 1,024 request bytes and seed 7. The four- and sixteen-reply shapes carried exactly 4,080 gRPC-framed HTTP/2 DATA payload bytes per stream. Clean native and Tonic used the same unmodified shipping executable at `84a79e840bca6f58665ed1d275e9dd1063036c75`; the second native executable used the previously documented grant.

Each entry shows **number of writes / bytes in those writes**, summed across the two connections. DATA-bearing includes any write containing DATA, with all co-written bytes. Initial-only or trailer-only can hold headers for multiple streams. Mixed/control covers everything else, including teardown. Counts apply to successful writes on the accepted server socket, independently matched to client reads through every response frame. The packed raw file preserves the full order and byte composition of each write on each connection.

| Replies | In flight | Server | Initial-only | DATA-bearing | Trailer-only | Mixed/control |
|---:|---:|---|---:|---:|---:|---:|
| 4 | 1 | Native | 96 / 1,240 | 96 / 393,526 | 0 / 0 | 7 / 156 |
| 4 | 1 | Grant | 96 / 1,240 | 96 / 393,526 | 0 / 0 | 5 / 122 |
| 4 | 1 | Tonic | 48 / 599 | 96 / 393,190 | 96 / 982 | 6 / 144 |
| 16 | 1 | Native | 96 / 1,240 | 96 / 393,526 | 0 / 0 | 4 / 122 |
| 16 | 1 | Grant | 96 / 1,240 | 96 / 393,526 | 0 / 0 | 5 / 139 |
| 16 | 1 | Tonic | 88 / 1,126 | 192 / 393,504 | 96 / 982 | 5 / 110 |
| 4 | 8 | Native | 8 / 232 | 92 / 394,482 | 0 / 0 | 5 / 174 |
| 4 | 8 | Grant | 8 / 184 | 91 / 394,582 | 0 / 0 | 5 / 139 |
| 4 | 8 | Tonic | 3 / 36 | 96 / 393,730 | 79 / 982 | 5 / 127 |
| 16 | 8 | Native | 96 / 1,240 | 29 / 392,726 | 10 / 800 | 4 / 122 |
| 16 | 8 | Grant | 96 / 1,240 | 38 / 393,526 | 0 / 0 | 5 / 139 |
| 16 | 8 | Tonic | 3 / 36 | 192 / 394,614 | 71 / 962 | 5 / 127 |

At sixteen replies and concurrency eight, native's initial-only result held in both blocks (32/32 and 64/64). Its 29 DATA-bearing writes averaged 13,542 bytes, against 10,356 for the grant's 38. Eight clean streams and 73 grant streams shared their trailer with their own DATA; Tonic shared none. Tonic emitted 192 DATA frames in this shape versus 96 for either native server. At four replies and the same concurrency, clean native instead emitted just eight initial-only writes for 96 calls. These are observations under strace. They establish frame placement and the shape dependence of writes, without identifying the producer's state at header emission or estimating syscall costs.

## Where server instruction pointers landed

In a separate run without strace, Linux software task-clock events sampled user-space instruction pointers on every live thread of the **clean** native and Tonic servers. Two interleaved blocks per implementation and shape completed 32,768 successful C8 calls per cell (262,144 total). The nominal sampling period was 250,000 task-clock nanoseconds. All 16,711 recorded IPs came from the two Tokio worker threads; every ring was drained after disabling events with zero lost records, and the set of three threads was stable in every cell.

| Clean server | Symbol or group | Four replies | Sixteen replies |
|---|---|---:|---:|
| Native | `pbrs_grpc::server::drain::send_stream_response` | 95 / 2,601 (3.7%) | 240 / 4,038 (5.9%) |
| Native | Benchmark streaming producer, typed Tokio sender and `StreamSender::send_framed` combined | 88 / 2,601 (3.4%) | 310 / 4,038 (7.7%) |
| Tonic | Response encoder's `MapErr<EncodeBody<…>>::poll_frame` | 60 / 5,454 (1.1%) | 148 / 4,618 (3.2%) |

The native drain increased in each block (52/1,491 to 112/1,854, and 43/1,110 to 128/2,184). Both implementations spend observable user CPU on per-reply work. A wide share landed in the stripped system C library (native 802/2,601 and 1,227/4,038); the sampler retains it as an unresolved image. The shipping binary has a symbol table but no source-line debug information. Attribution is to the interrupted instruction's enclosing symbol, including inlined work. The samples are neither inclusive call stacks nor a measurement of blocking time. The earlier independently timed cells provide the CPU/RPC comparison.

The host allowed `perf_event_open` on child userspace task-clock events with `perf_event_paranoid=2`. There was no `perf` executable or mounted tracefs. Per-thread voluntary/involuntary context switches and scheduler statistics were available through `/proc` and are retained in the raw profile. With C8 sixteen replies, native's two runs saw 18,637 and 25,581 voluntary switches; Tonic saw 18,333 and 6,623. These counts do not identify a Tokio task or its waker. Both workers shared CPU 1, so the counts should not be generalized to a wider server runtime.

**Next decision.** Keep the shipping scheduler. At initial response HEADERS dequeue under the existing stream lock, sample whether the same stream's first DATA is already queued. A matched observation at the first producer/drain receive can distinguish available DATA passed over by arbitration from DATA still awaiting production. Compare four and sixteen replies at C1/C8 and include the paced first-reply control. Keep immediate header delivery if DATA is absent. Investigate an immediate-ready first-DATA option only if eligible calls form a substantial fraction of the 96 isolated initial writes; preserving first-reply latency and reducing total writes are independent requirements. The observation points at this commit are `pbrs-grpc/src/h2_backend/proto/streams/prioritize.rs:984`, `pbrs-grpc/src/server/drain.rs:654` and `:1033`. The benchmark producer starts its depth-eight channel in `rpc-bench/src/native_prost.rs:306`.

## Verify and replay

`python3 report.py` validates and prints the pinned observations. The two gzip files are ordinary JSON. Each write row is `[syscall, initial-header bytes, DATA-frame bytes, trailing-header bytes, other-frame bytes, bytes after last peer read]`; the last field is a subset of sent bytes. It can contain unread teardown. The profile stores every sampled leaf symbol histogram per cell and the symbol name map keyed by ELF address, plus per-thread switches, sample counts and scheduler statistics. The report verifies both binary hashes against the earlier packet.

Use the [existing terminal-grant reproduction instructions](../terminal-grant/README.md) to prepare the two uninstrumented executables if necessary. Set `BASE`, `CANDIDATE` and `REPO` to absolute paths, with `REPO` containing the committed terminal-grant harness and H2 syscall decoder. From this packet directory:

```sh
python3 writes.py --base "$BASE" --candidate "$CANDIDATE" --repo "$REPO" --output /tmp/ordered-writes.json.gz
python3 writes.py --check --output /tmp/ordered-writes.json.gz
python3 cpu_samples.py --base "$BASE" --out /tmp/server-profile.json.gz
```

The sampler requires x86-64 Linux, readable `/proc` for its own server child, an ELF symbol table, GNU `nm`/`readelf` and permission to open and map per-thread userspace sampling events. An unavailable sampling event or lost record fails the run. No repository build or hosted job is needed when the two executables are retained.
