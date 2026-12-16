# Follow the first reply through the server

Use a fresh output directory on Linux x86-64 from the repository root.
The [build script](build.sh) needs Rust 1.100.0, Python 3.11+, protoc 35.1,
a C compiler and cached Cargo dependencies. The checkout must contain
[525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3).
This is the same benchmark revision used for [RX-10o](../rx-10o/README.md)
and [RX-10p](../rx-10p/README.md).

```bash
set -euo pipefail
d=docs/evidence/rx-10q
out=$(mktemp -d)
bash "$d/build.sh" "$out/build"
```

For a preparation check only, use a separate directory and append
`--prepare`. This prepares the source copies, resolves their dependencies
offline and builds the socket observer. A full build additionally compiles
the stock and instrumented release binaries. Both use the locked
`rpc-bench` dependency versions with default features off. The capture
records SHA-256 hashes and runs a fresh loopback connection per launch.
[Run and analyze the capture](README.md).

## What the timestamps measure

[The observer](prepare_channels.py) extends the existing per-stream
records with four 64-bit nanosecond timestamps on `CLOCK_MONOTONIC_RAW`.
The compact records use offsets from each client's call start. The
client and server run on the same host.

| Field | Event on the first successful response |
| --- | --- |
| `send_start` | The producer has built the message and is about to call `send`. |
| `send_complete` | The producer's first `send().await` has returned success. |
| `receive` | The receiver has popped the first channel item, before returning queue capacity or draining another item. |
| `data_submit` | The server holds the HTTP/2 stream lock and passes the first nonempty DATA frame to the output scheduler. |

Each handler passes its stream ID to its response channel at construction.
The producer task keeps the same ID. The receiver takes the ID once at
its first successful pop, including the batched receive path. The two
HTTP/2 implementations read the ID from the actual DATA frame. The
[existing socket observer](../rx-10k/socket.c) then bounds the first
payload write by syscall entry and return. A frame can carry multiple
messages, and the headers and payload can share a syscall.

A different worker can receive the message before the producer resumes.
The send interval bounds publication. When receive follows send completion,
the difference bounds the time from publication to the recorded receive
event from below. It can include scheduling and preemption, even just
after the pop. Time from first pop to DATA submission also includes
batching, encoding, waiting for capacity and acquiring the stream lock. Time after submission includes connection
polling, buffering and the transport writer. These boundaries alone
cannot distinguish individual causes within a phase.

The probe edits disposable source copies, including Tokio and both
HTTP/2 stacks. It adds no task, payload bytes, protocol headers or
scheduling decisions. Timestamp reads and recorder writes still cost
time. Use uninstrumented stock and repeat launches for performance
comparisons. Traced calls diagnose where to investigate next.
