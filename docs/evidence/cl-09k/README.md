# Reusing a cancellation waiter on an open stream

**Keep the existing upload pump.** Reuse saved about 96 client
instructions per interactive exchange (0.715%). That missed the 2%
resource target. Allocations and requested bytes were identical in all
eight pairs on open streams. The closed control bypassed the change
and still showed large swings in CPU and tail latency.

CL-09k · December 16, 2026 · [Baseline 61b9ac3](https://github.com/mingley/pure-protobuf/commit/61b9ac333a13dc20ee761594c3d9d0b238ead1ab) · [Held patch](wait.patch) · [Paired results](summary.jsonl)

The [earlier SX profile](../sx-client-stream/README.md) counted 2,708
upload instructions per exchange. A live upload can register and discard
a cancellation waiter every time it waits for another message. The trial
kept one waiter across receives and waits for compressed output to drain.

## What changed on a 54-byte message?

| Case | Client instructions per exchange, baseline → trial | CPU ratio | Elapsed ratio | Batch p99 ratio | Lower p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Interactive | 13,403 → 13,307 | 0.882× | 0.887× | 0.969× | 2/4 |
| Bulk | 4,570 → 4,562 | 0.941× | 0.980× | 0.900× | 2/4 |
| Closed control | 5,472 → 5,468 | 1.156× | 1.156× | 1.197× | 1/4 |

[Callgrind](cg.jsonl) recorded two pairs of 512 exchanges per case.
The [timing pass](time.jsonl) used four pairs of 8,192. Ratios are
medians of trial divided by baseline within each pair. Lower is better.
Interactive CPU and elapsed time improved in all four pairs. In the
closed control, CPU ratios ranged from 0.65× to 2.38× and p99 from
0.79× to 3.41×. The [before](pre) and [after](post) cgroup throttle
counts matched. These short local runs cannot establish a speedup.

[Allocation counting](count.jsonl) used a separate build with two pairs
of 1,024 exchanges for each payload size. Interactive exchanges requested
two allocations totaling 111 bytes at 54 bytes and 2,050 bytes at 1,024
bytes in both builds. Only one closed-control pair differed. These counts
include successful allocations and reallocations. Retained memory remains
unmeasured.

## What the probe measures

[The client](../sv-09e/live.rs) sends distinct, ordered `HelloRequest`
messages through `Channel::bidi` and checks every echoed name, reply count
and successful EOF. A 52-byte name yields a 54-byte protobuf payload. A
1,021-byte name yields 1,024 bytes. The gRPC envelope adds five bytes.
Each client uses a fresh [baseline Router](../sv-09e/probe.rs) process
over plaintext HTTP/2 without a deadline. The two processes each run
a current-thread Tokio runtime. CPU 3 ran the client and CPU 2 the server.

| Case | Work per batch | Measured window |
| --- | --- | --- |
| Interactive | Send one, read one | Exchanges on one open RPC |
| Bulk | Send 16, read 16 | Exchanges on one open RPC |
| Closed | Queue 16, close the sender, await the call, read 16 | A fresh RPC including final status |

The open cases prime one stream with an empty exchange and verify final
status after measurement. All cases warm up with 64 additional exchanges.
The closed control completes four warmup RPCs. The [runner](run.py)
alternates build order and verifies server call counts. Latency covers
a whole batch. An exchange is a message and its reply.

Callgrind collects only inside `prep_srv::live_window`. That includes
the application task, clock reads, response verification, upload pump
and connection work. A task left runnable during warmup can run inside
the window. The collector requires one instruction profile with a positive
summary matching its total and the expected window symbol.

An earlier [policy retry run](policy_retry.txt) passed all 90 tests with
the same [client source](client.sha256) and [regression test](idle-cancel.patch).
After three replies, the test cancels while both halves remain open.
It requires the independent HTTP/2 peer to see CANCEL and the sender to
close without another response read, with retries enabled and disabled.

## Replay

From the repository root, verify the [binary hashes](binaries.sha256),
raw schedules and summaries with Python 3.11+, Bash and GNU coreutils.
[Replay](replay.py) checks pair order and denominators. The
[recorded schedule](recorded.py) pins both CPU assignments and the
build used for each endpoint.

```bash
export root="$PWD"
script=docs/evidence/cl-09k/replay.sh
bash "$script" check
```

To check the patch and repeat the cancellation tests, prepare a fresh
source archive outside the repository. Only the Cargo command builds tests.

```bash
work=$(mktemp -d)
bash "$script" prepare "$work/test"
(cd "$work/test/src" && cargo test --offline --locked -p pbrs-grpc --test policy_retry)
```

For a fresh measurement use Linux x86-64 with cgroup v2, Rust 1.100.0,
protoc 35.1, cached dependencies, GNU patch, taskset and Valgrind 3.24.
The shared [build](../sv-09e/build.sh) enables Prost and uses release
opt-level 2, 16 codegen units and LTO off. The echo path uses native
bindings. Choose two distinct permitted CPUs. Fresh builds can have
different binary hashes. This experiment leaves TLS, competing streams,
other peers and a Tonic comparison open.

```bash
CLIENT_CPU=3 SERVER_CPU=2 bash "$script" run "$work/measure"
```
