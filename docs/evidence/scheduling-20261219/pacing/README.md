# Independent constant-rate dispatch

**Keep the patch disabled.** Independent dispatch reduced median lag in
all 32 ordinary RPC comparisons. Rejections rose from 1,006 to 1,125 per
156,000 offers. The original driver completed every offer in 23 of 32 runs
and the candidate in 24. Neither driver passed the 10% lag screen. In
complete candidate runs, lag p50 was 13.9–29.1% of completion p50.

## Results

Arrows compare the original driver with independent dispatch. Lag and
end-to-end latency use µs. Client CPU uses ms. Rejections cover 13,000
or 26,000 offers per row per driver. Each row has four blocks. The last
three columns count pairs in which both drivers completed every RPC and
give their end-to-end latencies.

| Offers/s | Client → server | Rejected | Lag p50 | Lag p99 | Client CPU | Pairs | End p50 | End p99 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 3,250 | Ready tasks | 0 → 0 | 693 → 23 | 26,526 → 70 | 50 → 42 | – | – | – |
| 3,250 | Native → Native | 0 → 91 | 695 → 24 | 1,872 → 157 | 184 → 267 | 3 | 900 → 128 | 2,177 → 4,456 |
| 3,250 | Native → Tonic | 0 → 33 | 697 → 20 | 1,528 → 288 | 201 → 268 | 3 | 871 → 140 | 2,061 → 1,721 |
| 3,250 | Tonic → Native | 50 → 0 | 689 → 26 | 1,532 → 142 | 242 → 373 | 3 | 900 → 145 | 1,786 → 383 |
| 3,250 | Tonic → Tonic | 16 → 0 | 699 → 28 | 1,836 → 105 | 261 → 400 | 3 | 931 → 174 | 2,147 → 754 |
| 6,500 | Ready tasks | 52 → 0 | 594 → 14 | 3,688 → 50 | 49 → 75 | – | – | – |
| 6,500 | Native → Native | 163 → 75 | 714 → 18 | 6,697 → 167 | 243 → 402 | 1 | 903 → 78 | 2,015 → 225 |
| 6,500 | Native → Tonic | 27 → 537 | 711 → 20 | 1,477 → 11,214 | 227 → 458 | 0 | – | – |
| 6,500 | Tonic → Native | 675 → 130 | 719 → 19 | 10,464 → 77 | 370 → 556 | 1 | 938 → 108 | 1,780 → 257 |
| 6,500 | Tonic → Tonic | 75 → 259 | 709 → 19 | 3,813 → 521 | 350 → 607 | 1 | 1,058 → 106 | 2,303 → 3,966 |

Across the 15 complete pairs, median first reply and completion latency
fell in every pair. Each p99 worsened in six pairs. The median change in
client CPU across these within-pair ratios was +46%. At 6,500/s, native
to Tonic rejected 537 offers with independent dispatch versus 27 originally.
No block for that workload completed on both drivers.

The dispatcher started 154,875 ordinary calls. Of those, 154,865 needed
a worker handoff and ten finished on the first poll. All 39,000 ready
tasks finished on the dispatcher. The original driver missed 52. The
median of the candidate's per-window lag p50s was 20.0 µs for ready tasks
and 20.3 µs for ordinary RPCs. All 32 slow controls exited with status 1.
The original driver rejected 46,650 and the candidate 45,613 of 78,000
offers each. The cgroup reported no new throttling in any window.

## What changes

The earlier [timer worker](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-constant-pacing-20261211/README.md)
sent each wake back to the driver. [Asynchronous timerfd](https://github.com/mingley/pure-protobuf/tree/81f6bf09dc4cdba57555f91159168395e1c0cc71/docs/evidence/upload-20261219/timer)
used the client runtime to wake the driver. Both still queued a task for
the first poll.

[This experiment](dispatch.patch) puts the clock, admission and first
poll on one Linux thread per schedule. It shares the two client CPUs
with both Tokio workers. The dispatcher blocks on a single periodic
[monotonic timerfd](https://man7.org/linux/man-pages/man2/timerfd_create.2.html)
without spinning. Elapsed ticks wake the thread. The original arrival
sequence determines which offers are due, including late arrivals.

Lag still ends at the first poll of the wrapped call or at rejection.
The first poll starts the timeout and polls the actual RPC on the
dispatcher. A ready task finishes there. For a pending call the same
pinned future moves to the original client runtime for an unconditional
[second poll with its new waker](https://doc.rust-lang.org/std/future/trait.Future.html#tymethod.poll).
The original permit, deadline, scheduled
arrival and latency samples stay with that call. First reply and completion
include handoff time. A start does not imply that a request reached the wire.

The patch selects untraced, sampled, constant-rate CLI runs at 1,000–10,000
offers/s on a multithreaded Linux runtime. WorkerService, closed-loop,
Poisson and traced runs keep the original driver. Cancellation closes the
result channel and joins the dispatcher. It checks cancellation at every
offer and interrupted read. The longest configured timer period is 1 ms.
OS scheduling and work inside the current poll can still delay cancellation.

## Reading the evidence

The [112-window schedule](https://github.com/mingley/pure-protobuf/blob/81f6bf09dc4cdba57555f91159168395e1c0cc71/docs/evidence/upload-20261219/timer/timer.py) alternates
the endpoint CPU masks between 1–2 and 3–4 each block. The last two
blocks reverse the driver order of the first two for each workload.
Each RPC uses a single plaintext connection, Prost, identity compression,
a 1 KiB request and four 1 KiB replies with length checks. Ordinary runs
have 32 warmups. Positive controls use one warmup and a Tonic server
with 20 ms between replies. Each process uses two Tokio workers. The
admission cap is 128 and the first offer is due at zero. Each client
offers 3,250 or 6,500 calls over one nominal second with a 60 s ceiling.
Ready controls test the full scheduler with an immediately ready task.
They do not exercise a pending handoff in the candidate.

The [samples](samples.csv) include every window. All admitted calls must
complete for the accounting checks to pass. That gives the original
client's start count. The dispatcher also reports starts from its lag
samples after subtracting rejections and counts pending handoffs directly.
A complete RPC run meets the median lag screen when lag p50 is at most
10% of completion p50.

The [preflight](preflight.json) invokes each binary under both masks and
checks the live [affinity](https://man7.org/linux/man-pages/man2/sched_getaffinity.2.html)
of each observed thread, including the dispatcher. These short controls are
separate from the timed windows. The capture checks the executable hashes
against preflight before and after every block.

Client CPU and context switches use Linux child resource totals at reap,
including setup, warmup, shutdown and retired threads. Server CPU subtracts
the client from both child lifetimes. The raw records preserve the process
counter samples separately. The [summary](summary.csv) totals counts and
takes medians of per-window CPU and scheduling percentiles across all four
blocks. First reply, service and completion columns use only pairs in which
both drivers completed every offer. Blank entries indicate no applicable
measurement.

These diagnostics use a shared host, short warmups and one second of
offers per window, with fewer than 10,000 samples per p99. Four paired
blocks cannot qualify a transport result under the [benchmark contract](https://github.com/mingley/pure-protobuf/blob/81f6bf09dc4cdba57555f91159168395e1c0cc71/docs/benchmark-contract.md).

## Replay

Run the [driver](pacing.py) from the repository root on
`81f6bf09dc4cdba57555f91159168395e1c0cc71`. Use Linux, Python 3.10+
and rustc 1.100.0. Build once from that revision, then apply the patch and
build again. The first binary serves both clients. Set `study` to this
evidence directory and `out` to a fresh directory outside the checkout.

```sh
set -e
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="$out/target" RUST_TEST_THREADS=1
mkdir -p "$out"
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml -j2
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/before"
git apply --index "$study/dispatch.patch"
git write-tree
cargo test --locked --release --manifest-path rpc-bench/Cargo.toml --bin rpc-bench -j2
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml -j2
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/dispatch"
python3 -B "$study/pacing.py" preflight "$out/before" "$out/dispatch" "$out"
for block in 0 1 2 3
do
    python3 -B "$study/pacing.py" capture "$out/before" "$out/dispatch" "$out" --block "$block"
done
python3 -B "$study/pacing.py" report "$out"
```

The patched tree is `eb4be13e12e2cf7f2c82413d47553a70417769bf`.
The [build records](builds.json) identify both Cargo artifacts and their
corresponding binary copies.
The candidate passed [118 release unit tests](tests.txt).
Exclude other builds, tests and timed workloads during capture.
To audit the archived results alone, use
`python3 -B "$study/pacing.py" report "$study"` at the repository root.
The four compressed JSON Lines files include binary and harness hashes,
CLI measurements, histograms, terminal counts, exit codes and child usage.
