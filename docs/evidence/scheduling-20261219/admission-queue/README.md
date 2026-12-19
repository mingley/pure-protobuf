# Admission under a stream limit

[The next comparison](indexed/) covers indexed insertion, cancellation,
replacement, retained space and fixed-server RPC latency. This page
records the earlier change to repeated polling.

A request waiting for a connection-wide slot belongs to one connection.
The engine registers its task and drains pending waiters under the same
lock. The drain consumes each registration before unlocking. Finding an
old task during a subsequent poll proves that the slot is still queued.
[86be246f](https://github.com/mingley/pure-protobuf/commit/86be246fda6c9f1db4e5deb04d6b557778dc1bfb)
uses that fact to avoid looking up the same entry on every poll.

Repeated registration takes constant time. Each insertion still scans
for cancellations, so filling a queue of N requests takes O(N²) work.
Cancelling a request still releases its task immediately. A weak slot
and its allocation header can now survive ordinary repolls until another
insertion, a capacity change or connection teardown. Only insertion
grows the list and it prunes dead slots first. A stalled connection can
retain these headers up to its peak waiter count. This changes no stream
limit or byte credit. Uncontended calls bypass the queue.

## Comparison

[Default release](cases.md) · [Samples](samples.csv) ·
[Single codegen unit and fat LTO](lto/cases.md) · [Samples](lto/samples.csv)

| Work | Waiters | Before ns | Reuse ns | Speedup | Wins | LTO speedup | LTO wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 1 | 49.1 | 49.4 | 0.987× | 3/10 | 0.991× | 4/10 |
| Burst | 1,024 | 635.7 | 336.2 | 1.900× | 10/10 | 1.907× | 10/10 |
| Repoll | 8 | 31.2 | 27.2 | 1.155× | 9/10 | 1.119× | 10/10 |
| Repoll | 64 | 75.0 | 27.5 | 2.734× | 10/10 | 2.699× | 10/10 |
| Repoll | 1,024 | 923.9 | 28.8 | 32.319× | 10/10 | 31.759× | 10/10 |
| Replace | 1,024 | 929.2 | 29.7 | 31.192× | 10/10 | 32.680× | 10/10 |
| Cancel | 1,024 | 1,198.8 | 624.6 | 1.915× | 10/10 | 1.916× | 10/10 |

The one-waiter burst lost about 1% in both builds. The other 19 cases
improved by paired median in both. [Release binaries](binaries.sha256) ·
[LTO binaries](lto/binaries.sha256)

Time in ns per waiter including deferred task callbacks. Ratios compare
the old time with the new one in the same block. Wins count blocks with
a shorter elapsed time. These are Linux x86-64 measurements of the queue
operations alone. They exclude acquiring the connection lock, network
traffic, scheduling and application work.

The [driver](driver.rs) creates a different reference-counted task per
waiter. A burst fills and drains the queue, then drops the slots. Repoll
keeps the task. Replace alternates between two task owners per waiter.
Cancel drops and replaces one waiter at a time. These last three start
with a full queue and drain after timing. Every run checks notification
counts for both owners. The [runner](run.py) extracts the production
registration, drain and callback code at each revision and builds it
with atomic-waker 1.1.2. The rest of the HTTP/2 engine is omitted.
Ten blocks shuffle case order and alternate which build runs first.

## Replay

Use Rust 1.100 and Python 3.11+ on Linux. Reserve one CPU for timing.
From a checkout containing both commits, build before measuring.

```bash
d=docs/evidence/scheduling-20261219/admission-queue
run=$(mktemp -d)
python3 -B "$d/run.py" build "$run/default"
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  python3 -B "$d/run.py" build "$run/lto"
for config in default lto; do
  taskset -c 3 python3 -B "$d/run.py" measure "$run/$config"
  python3 -B "$d/run.py" report "$run/$config"
done
cargo test --locked -p pbrs-grpc --lib --test client_upload_flow --test resource_bounds \
  --test deadline_admission --test server_stream_reset -- --test-threads=1
```

All 1,150 library and integration tests passed. The queue test exercises
64 slots across three rounds, drops 63 callers, repolls the survivor
and admits another waiter. Two successive drains deliver one notification
per live waiter and no duplicate.

## Verification with the queue change

The [combined revision](https://github.com/mingley/pure-protobuf/commit/3678399d7c01c1cdef9c21873b599721f3aeb6de)
passed 1,527 tests in 27 binaries and strict Clippy. Two resource
campaigns use separate drivers. [CI passed](https://github.com/mingley/pure-protobuf/actions/runs/50529669857).
The [peer results](interop.csv) match the [previous 180 outcomes](../candidate-interop.csv)
case for case. Of these, 146 passed and 34 remain unsupported. The
mixed-peer runners lack per-message compression checks in 32 cases.
Two Tonic client cases lack an explicit cancel handle after the first
response. Both retry clients completed seven calls in nine attempts.

Nine additional checks used local peers. The client passed GOAWAY,
three reset positions, PING, stream limits and two padding cases. The
server negotiated h2 over TLS 1.3, rejected HTTP/1.1 alone, presented a
certificate and served a TLS unary call. The local TLS check excludes
the upstream probe and server framing tests.

Use the [same test list and peer commands](../README.md#returning-credit-and-waking-blocked-senders).
For the local checks, start in the repository root and use the same
debug binaries throughout.

```bash
target="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --target-dir "$target" -p pbrs-grpc --bin pbrs-grpc-http2-client \
  --bin pbrs-grpc-interop-client --bin pbrs-grpc-interop-server
export GRPC_HTTP2_CLIENT="$target/debug/pbrs-grpc-http2-client"
export GRPC_INTEROP_KERNEL_CLIENT="$target/debug/pbrs-grpc-interop-client"
export GRPC_INTEROP_KERNEL_SERVER="$target/debug/pbrs-grpc-interop-server"
bash scripts/grpc-http2-interop.sh --skip-build
bash scripts/grpc-http2-server-interop.sh --skip-build --skip-upstream --cases server_tls_probe
```
