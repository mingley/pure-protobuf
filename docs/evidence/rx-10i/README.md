# Why four replies wait before the handler runs

**With eight queue slots, 952 of 16,324 pbrs calls needed a second
poll even though HTTP/2 had seen the full request.** Tonic needed one
poll for all 16,275 comparable calls. With one queue slot, neither
server needed a second poll in this group.

[Endpoint results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Previous trace](../rx-10h/README.md) · [Samples](polls.json.gz) ·
[Replay](#replay)

## The same calls, stage by stage

A poll lets the server advance an RPC until it must wait or finishes.
We measured each poll up to the point when HTTP/2 queued the response
headers. For each stream the time between polls is the total interval
minus the wall time inside the polls. Poll time includes lock waits and
OS preemption. The CPU clock runs on the thread executing each poll.

These are medians of four block p99s in µs. The table includes streams
where HTTP/2 observed the last request DATA frame by first poll entry.
Compare within each row. Different streams can set each p99.

| Server measurement | pbrs, 8 slots | Tonic, 8 | pbrs, 1 | Tonic, 1 |
| --- | ---: | ---: | ---: | ---: |
| Streams requiring another poll | 952/16,324 | 0/16,275 | 0/16,294 | 0/16,291 |
| HTTP/2 dequeue to headers | 434.78 | 113.70 | 32.77 | 118.98 |
| First poll to headers | 434.38 | 39.75 | 24.47 | 28.07 |
| Inside polls, wall | 32.14 | 39.75 | 24.47 | 28.07 |
| Inside polls, CPU | 28.92 | 24.42 | 22.41 | 18.59 |
| Between polls | **420.19** | 0 | 0 | 0 |
| Validate request and prepare channel | 0.83 | 0.78 | 0.71 | 0.80 |
| Spawn producer | 22.08 | 0.48 | 10.62 | 0.49 |

Every one of the 952 pbrs streams had exactly two polls. The final DATA
marker preceded HTTP/2 dequeue. The handler started later than all the
in-poll wall time combined, so the gap preceded validation. The median
gap was 142.68 µs. The producer can start on another worker before
`spawn` returns or after headers go out.

**What dominated the tail?** We took the slowest 1% of those 16,324
streams by first poll to headers, 41 per block. Of 164 calls, 162
needed another poll. Across the same 164 calls, **829.28 of 847.23 µs**
on average elapsed between polls. The clock inside polls measured
17.95 µs on average. With late DATA included, the slowest 164 Tonic
calls at depth eight included 73 with late DATA, against four on pbrs.

## Checking Tokio's budget

A [second native run](budget.json.gz) sampled
`tokio::task::coop::has_budget_remaining()` just before
[`run_handler`](../../../pbrs-grpc/src/server/drain.rs) races the handler
against a client reset. In [the pinned Tokio 1.53.1](../../../rpc-bench/Cargo.lock),
`src/macros/select.rs:667` checks the task budget before polling either
branch. When the budget is exhausted, `src/task/coop/mod.rs:371` registers
the waker and returns `Pending`. The probe left that behavior unchanged.

| Slots | DATA by first poll | Entered `select!` in first poll | No budget | Handler began in a later poll |
| --- | ---: | ---: | ---: | ---: |
| 8 | 16,327 | 16,327 | 851 | 851 |
| 1 | 16,299 | 16,299 | 0 | 0 |

The two rightmost columns matched **stream for stream**. Counts at eight
slots were 116, 264, 208 and 263 across four blocks. This run completed
32,768 calls without errors or cgroup throttling. Its [replay](budget.py)
checks the DATA flag, poll count, poll number at `select!` entry, remaining
budget flag and poll number at handler entry. We retained these five
values per stream after checking the original timestamps.

This localizes one delay on the shared connection task. It leaves open
which earlier operations spent the budget. Measure that before changing
the server. Check untraced first response and completion from the client
to catch delays that simply move into the HTTP/2 accept queue. Include
other connections, unary calls, deadlines, cancellation and flow control.

## What the client saw

One stock pbrs client kept eight calls in flight on one plaintext
loopback connection. Both servers used Prost 0.14.4 and returned four
1 KiB messages for a 1 KiB request. The client checked lengths, count
and status. Each process used two Tokio 1.53.1 workers on CPUs 0–3 of
one Linux x86-64 host. No warmup or compression.

| Server | Slots | First reply p99, stock µs | With probes µs |
| --- | ---: | ---: | ---: |
| pbrs | 8 | 1,168 | 908 |
| Tonic 0.14.6 | 8 | 589 | 427 |
| pbrs | 1 | 513 | 546 |
| Tonic 0.14.6 | 1 | 490 | 401 |

All 131,072 calls succeeded, with no observed cgroup throttling. The
four blocks crossed server and observer order. Tonic led in all four
untraced eight-slot blocks. The one-slot results varied, including a
6,045 µs Tonic block. Instrumentation shifted the tails. The single
connection and closed-loop load do not establish production capacity.

[The probe](marks.rs) follows individual admitted futures on pbrs and
Hyper's service polls on Tonic. Hyper calls the service before dispatch.
Native builds the request inside the admitted future. Dequeue to headers
includes both setup paths. The [socket observer](../rx-10f/socket.c)
checks frame order, byte totals and end-of-stream markers. It skips
payload contents. The archive stores the ten [earlier intervals](../rx-10h/README.md),
poll count, in-poll wall and CPU ns, then offsets from the first poll
for handler entry, spawn, spawn return and producer start.

## Replay

Run from the project root with Python 3.12.

```sh
d=docs/evidence/rx-10i
python3 -B "$d/test_polls.py"
python3 -B "$d/polls.py"
python3 -B "$d/budget.py"
```

To capture new data on Linux x86-64, use a C compiler, Rust 1.100.0 and
the [tested source](https://github.com/mingley/pure-protobuf/commit/8f86430a5cf58a25b4b008b655ee3b75e8a60ff2).
The [build helper](prepare.py) patches temporary copies of the native
transport, Hyper 1.11.0 and h2 0.4.19. It verifies registry checksums and
dependency versions. Use the instrumented servers only with this
single-connection workload. For a short check, run `polls.py` with
`--pilot` and a separate output file.

```bash
set -euo pipefail
d="$PWD/docs/evidence/rx-10i"
out=$(mktemp -d)
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
mkdir "$out/stock-src"
git archive 8f86430a5cf58a25b4b008b655ee3b75e8a60ff2 Cargo.toml Cargo.lock README.md \
    build.rs src vendor pbrs-grpc proto rpc-bench protobuf-tonic \
    examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/stock-src"
cargo fetch --locked --manifest-path "$out/stock-src/rpc-bench/Cargo.toml"
python3 -B "$d/prepare.py" "$out/trace-src"
python3 -B "$d/prepare.py" --budget "$out/budget-src"
for arm in stock trace budget; do
    cargo build --locked --offline --release --no-default-features \
        --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
taskset -c 0-3 python3 -B "$d/polls.py" --capture "$out/stock" "$out/trace" \
    --data "$out/polls.json.gz"
taskset -c 0-3 python3 -B "$d/budget.py" --capture "$out/stock" "$out/budget" \
    --data "$out/budget.json.gz"
```
