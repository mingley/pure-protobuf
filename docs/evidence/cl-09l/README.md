# What does a client deadline add to a unary call?

**The trial saved 2,400 requested bytes per unary RPC with a five-second
deadline.** Server streaming saved 208 bytes. The number of allocation
requests stayed the same. We kept the patch out of the runtime pending
CPU, latency, cancellation and interoperability checks.

CL-09l · December 16, 2026 · [Baseline eaf9495](https://github.com/mingley/pure-protobuf/commit/eaf949585894c93a9e59e15edda4955ecea49b23) · [Trial patch](watcher.patch) · [All 96 pairs](count.jsonl)

## Client allocations per complete RPC with a deadline

| Method | Name bytes | Requests in either build | Baseline bytes | Trial bytes | Saved bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unary | 54 | 9 | 9,349 | 6,949 | 2,400 |
| Unary | 1,024 | 9 | 11,290 | 8,890 | 2,400 |
| Server stream | 54 | 13 | 5,541 | 5,333 | 208 |
| Server stream | 1,024 | 13 | 7,482 | 7,274 | 208 |
| Client stream | 54 | 11 | 10,045 | 10,045 | 0 |
| Client stream | 1,024 | 11 | 11,986 | 11,986 | 0 |
| Bidirectional | 54 | 16 | 8,405 | 8,405 | 0 |
| Bidirectional | 1,024 | 16 | 10,346 | 10,346 | 0 |

All 48 deadline-free pairs had identical request and byte counts.
Each row subtracts the 32-call total from the 128-call total and divides
by 96 to remove fixed costs. All three repeats agreed. The byte savings
also matched in both batch sizes before subtraction.

[Channel](../../../pbrs-grpc/src/client/call.rs) normally boxes an entire
race when a deadline is set. The trial keeps the operation in space
already reserved by the no-deadline branch. Only the cancellation waiter
and timer go in a box. A nested selector checks those signals before
polling the operation. That extra check still needs a CPU profile.

## What did we measure?

Both clients used a fixed native server on plaintext loopback. Each
process pair used one connection and one RPC at a time. The server
checked that each timeout was absent or within its cap. Each call sent
and returned one HelloRequest, including streaming calls. Sizes above
are the name field alone. The client checked the echo and success
status. The counter covers request construction through reply checks.
Each process ran eight warmups. Across both builds, 15,360 counted RPCs
and 1,536 warmups completed. Repeats ran baseline first, trial first,
then baseline first.

Separately, the [unpolled probe](unpolled.rs) compared the generated
Greeter and direct unary calls returning HelloReply. The 32-byte handle
used one 5,680-byte allocation on [baseline](base/inspect.txt) and
[trial](candidate/inspect.txt). Each API ran 64 warmed construction
checks per input, with 0 or 54 wire bytes and both deadline settings.
The [earlier SX study](../cl-09i/README.md) used a different message and
observed 5,176 bytes. SX sets no deadline in that workload.

[Unary poll prologues](stack.json) reserved 5,096 → 5,080 bytes for two
instances and 5,080 → 5,080 for a third. Two functions share a demangled
name, so the checker pairs the raw symbols across builds. This checks
entry reservations only. Peak stack, retained memory, throughput and
p99 remain unmeasured. All 127 deadline, cancellation and timeout
tests passed on the candidate, including both new regressions.
The shared selector also needs retry, hedge, reconnect and TLS coverage.

## Reproduce

Verify the saved results offline from the repository root with Python 3.11+.

```bash
d=docs/evidence/cl-09l
python3 -B "$d/check.py" saved
```

To rebuild, use Linux x86-64, GNU binutils, GNU patch, taskset, Rust
1.100.0, protoc 35.1 and cached locked dependencies. The [launcher](probe.sh)
uses one Cargo job, release opt-level 2, 16 codegen units and LTO off.
It adapts the [existing client probe](../cl-09b/README.md) and checks
[assembled inputs](inputs.sha256). The [original](base/count.sha256)
and [trial](candidate/count.sha256) executable hashes can change on a
rebuild. Choose one permitted CPU for the pair. We used CPU 4.

```bash
set -euo pipefail
d=docs/evidence/cl-09l
out=$(mktemp -d)/calls
bash "$d/probe.sh" prepare "$out"
bash "$d/probe.sh" build "$out" base
bash "$d/probe.sh" build "$out" candidate
CPU=4 bash "$d/probe.sh" counts "$out"
```

Run the new priority and unpolled-drop tests with the existing manual
clock test in the candidate tree left by the last build.

```bash
(
    cd "$out/src"
    CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 \
        cargo test --locked --offline -j1 -p pbrs-grpc --lib -- \
        deadline cancel timeout
)
```
