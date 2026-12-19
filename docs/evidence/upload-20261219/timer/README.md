# Linux timer pacing experiment

**Keep the patch disabled.** At 6,500 offers/s, rejections fell from 802 to
zero in 104,000 RPCs per driver. Neither driver met the scheduling lag limit
in any complete RPC run. The best timerfd run had median lag at 19.5% of
median completion against a 10% limit.

This is a short scheduler diagnostic. It cannot qualify a transport result under
the [benchmark contract](../../../benchmark-contract.md). Each run schedules one
second of offers, below the 10,000 samples required for p99. There are four
paired blocks, short warmups and no confidence intervals.

[The patch](timer.patch) registers one nonblocking monotonic Linux
[timerfd](https://man7.org/linux/man-pages/man2/timerfd_create.2.html) per
constant-rate CLI schedule. Each future arrival arms a one-shot for the time
remaining to its original due time. [Tokio](https://docs.rs/tokio/1.53.1/tokio/io/unix/struct.AsyncFd.html)
awaits readability. Dropping the generator closes the descriptor and aborts
outstanding tasks. An initialization or timer I/O failure stops the experiment.
WorkerService, Poisson, closed-loop and non-Linux runs keep the existing wait.

## Results

Each arrow compares the original timer with timerfd. Lag and end-to-end
latency use µs. Client CPU uses ms. Rejections cover 13,000 or 26,000
offers per driver per row, across all four blocks. End-to-end columns
include only complete pairs. See the [first-reply and service
results](summary.csv) and [every window](samples.csv).

| Offers/s | Client → server | Rejected | Lag p50 | Lag p99 | Client CPU | Pairs | End p50 | End p99 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 3,250 | Ready tasks | 0 → 22 | 656 → 32 | 1,952 → 11,568 | 42 → 94 | – | – | – |
| 3,250 | Native → Native | 0 → 0 | 694 → 45 | 1,598 → 675 | 175 → 300 | 4 | 872 → 141 | 2,022 → 4,148 |
| 3,250 | Native → Tonic | 0 → 0 | 694 → 41 | 1,729 → 1,819 | 160 → 320 | 4 | 872 → 155 | 2,094 → 3,108 |
| 3,250 | Tonic → Native | 0 → 0 | 682 → 53 | 3,718 → 3,432 | 215 → 400 | 4 | 890 → 157 | 4,644 → 4,451 |
| 3,250 | Tonic → Tonic | 50 → 24 | 703 → 51 | 1,493 → 2,474 | 220 → 420 | 2 | 941 → 178 | 1,860 → 3,704 |
| 6,500 | Ready tasks | 0 → 0 | 613 → 31 | 1,997 → 4,194 | 55 → 193 | – | – | – |
| 6,500 | Native → Native | 125 → 0 | 709 → 35 | 3,688 → 248 | 270 → 490 | 2 | 967 → 105 | 2,056 → 1,130 |
| 6,500 | Native → Tonic | 434 → 0 | 713 → 36 | 4,380 → 238 | 240 → 450 | 3 | 944 → 110 | 1,763 → 819 |
| 6,500 | Tonic → Native | 206 → 0 | 697 → 40 | 1,642 → 985 | 315 → 705 | 3 | 959 → 127 | 1,958 → 855 |
| 6,500 | Tonic → Tonic | 37 → 0 | 687 → 37 | 4,874 → 450 | 320 → 625 | 3 | 985 → 119 | 2,121 → 2,644 |

Across the 32 ordinary RPC comparisons, timerfd reduced median lag in
all 32 and increased p99 lag in nine. Both drivers completed every offer
in 25 pairs. In these pairs timerfd cut median first-reply and end-to-end
latency every time. Each p99 increased in ten pairs. The median change
in client CPU was +96% across these 25 within-pair ratios.

Without a peer, timerfd increased p99 lag in seven of eight comparisons
and CPU in all eight. The slow Tonic controls rejected 45,820 and 45,594
of 78,000 offers per driver respectively. All 32 slow runs exited with
status 1. The cgroup reported no new throttling in any of the 112 windows.
These short samples cannot establish why individual stalls occurred.

## Replay

Use Linux, Python 3.10+ and disjoint CPU masks. Build the fixed server on
`94a5e8b813bac9bb33f4ffdcc0e353599e367a85`. Build both clients on
`8d143e42eecc06889c7a6dbcf983b0f4760135c4`, the second with
`git apply --index /path/to/timer.patch`. Keep separate copies of each binary.
The patched tree is `e300b9c75fe5107989099e9101946dd98a4d9be3`.
The original comparison used rustc 1.100.0, x86-64 Linux and no instrumented
Cargo features.

```sh
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml -j2
cargo test --locked --release --manifest-path rpc-bench/Cargo.toml --bin rpc-bench -j2
```

The patched binary passed [all 114 unit tests](tests.txt), including
offset, rejection, cancellation, worker and scheduling lag checks.

Run the [driver](timer.py) from the unpatched client repository root. Set
`driver` to the path of `timer.py`, `out` to a fresh output directory, and
`before`, `timer` and `server` to those three executables. Exclude all
concurrent builds, tests and timings.

```sh
for b in 0 1 2 3
do
    python3 -B "$driver" capture "$before" "$timer" "$server" "$out" --block "$b"
done
python3 -B "$driver" report "$out"
```

The four compressed JSON Lines files retain the binary and harness SHA-256s,
full CLI metrics and CPU measurements for every window. No per-offer tracing
was enabled. Running `report` on this directory verifies all schedules and
regenerates [samples.csv](samples.csv) and [summary.csv](summary.csv).

## Reading the measurements

Each case uses both driver orders on each CPU assignment. Masks 1–2 and 3–4
swap sides. Both processes have two Tokio workers. One plaintext connection
carries four 1 KiB replies per 1 KiB request, with Prost and identity
compression. The harness checks lengths on zero-filled payloads. The first
offer is due at zero. The 60 s ceiling leaves room for late wakes and the
admission cap stays at 128. Normal cases warm up with 32 RPCs. Slow Tonic
controls use one warmup and a 20 ms gap between replies to force overload at
both rates. The no-peer control runs ready tasks.

Lag measures time from the original due time to task start or rejection.
Client CPU includes startup, warmup and shutdown. Server CPU covers the client
window. RPC CPU uses process counters at 100 ticks per second. No-peer CPU
uses child resource usage. Combined CPU and context switch counts include the
entire lifetimes of both processes, or only the client on no-peer runs.
Per-window throttle deltas cover the whole cgroup.

A complete RPC run passes the median lag screen when lag p50 is at most
one-tenth of completion p50. This screen alone cannot certify headroom.

Summary counts are totals. CPU and lag columns are medians of all four
windows, including rejected offers. First reply, service and end-to-end
percentiles use only paired windows where both drivers completed every
offer. A blank means there was no applicable measurement. Compare individual
windows in samples.csv before interpreting any difference.
