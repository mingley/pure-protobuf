# What uses the server’s Tokio budget?

**Keep the current drain loop.** Skipping a final empty receive did
not improve first reply or completion p99 with eight queue slots.
With two connections, both got worse in three of four pairs.

[Endpoint results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Previous trace](../rx-10i/README.md) ·
[Tested source](https://github.com/mingley/pure-protobuf/commit/ee944ee9643b57af38020c7d9d5afebb8cc7d3cf) ·
[Replay](#replay)

## Where the budget ran out

A Tokio task can make a limited number of cooperative operations before
it has to yield. Requests on one HTTP/2 connection can share that budget.
The [server probe](prepare.py) records the budget on entry and exit of
each connection poll. Readiness and receive charges account for the full
difference. Each column covers 40,000 RPCs returning four messages.

| Server event | 8 slots | 1 slot |
| --- | ---: | ---: |
| Connection polls | 7,214 | 37,428 |
| Polls starting with less than 128 units | 3,556 | 15,372 |
| Read readiness charges | 23,911 | 18,233 |
| Write readiness charges | 84,735 | 66,728 |
| Batches with messages | 41,700 | 160,000 |
| Empty end-of-stream receives | 40,000 | 40,000 |
| **Total charged** | **190,346** | **284,961** |
| Handlers reaching `select!` with no budget | 2,140 | 0 |
| In-poll wake callbacks on this thread | 48,944 | 82,511 |
| In-poll wake callbacks from other threads | 52,300 | 42,297 |
| Wake callbacks while idle | 7,831 | 39,369 |

At eight slots, write readiness used the last unit in 317 polls, data
in 171, EOF in 147 and read readiness in 90. Of the 2,140 handler entries
with no budget, 909 followed a final write charge, 489 data, 412 EOF and
330 read. The fallback path delivered 13 messages without a batch charge.
The [raw counters](charge.json.gz) cover all 320,000 responses.

These are [readiness grants](counters.rs), including grants followed by
`WouldBlock`. One grant need not produce one write. A poll can inherit a
partly spent budget. Callbacks can coalesce and the snapshot reads wake
counters separately from completed polls. The last charge identifies
where the task ran out, without identifying the cause of a slow call.

## Uninstrumented trial

The [trial](candidate.patch) checked for a closed, empty channel with all
permits returned after a charged batch. It retained the deadline and reset
checks and the normal wait when out of budget. Only the trial server
changed. The base client used Prost 0.14.4, plaintext, eight calls in
flight and 1 KiB requests and replies. Each process used two Tokio worker
threads on shared CPUs 0–3 of an AMD EPYC 9V74 Linux VM. No CPU throttling
was recorded in either capture.

| Case | First p99 µs | Completion p99 µs | Successful RPC/s | Paired completion, base / trial | Same binary control |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8 slots | 619 → 625 | 650 → 656 | 44,814 → 45,528 | 0.96× | 1.12× |
| 1 slot | 679 → 374 | 852 → 462 | 28,884 → 33,752 | 1.73× | 0.82× |
| 8 slots, 2 connections | 307 → 430 | 319 → 446 | 97,567 → 81,902 | 0.76× | 0.86× |
| Unary | — | 249 → 220 | 89,260 → 89,877 | 1.24× | 1.11× |

The [client measurements](paired.json.gz) contain four balanced blocks of
10,000 calls per case and arm, all 640,000 successful. Arrows show medians
for base and trial. Ratios are medians of the four within-block ratios.
The separate control compares two starts of the same base binary. Its
eight-slot completion ratios ranged from 0.74× to 1.36×. The one-slot
result deserves a repeat, but misses the primary workload. No change to
the default queue depth follows from these local dev-loop results.

The [mixed smoke test](mixed.json.gz) completed all 74 small calls during
bulk traffic in both builds and 771 vs 790 bulk streams. Both admitted a
post-drain probe. This checks progress with pbrs messages. It does not
qualify fairness or compare with Tonic. The [additional tests](tests.patch)
cover outstanding permits, late errors and the four-reply terminal status.
All 45 focused checks passed with workspace Tokio 1.53.3. The benchmark
uses Tokio 1.53.1.

**Next experiment.** Preserve syscall boundaries and stream IDs. Count
header-only writes, DATA, trailers, payload continuations and writes
shared by streams. Measure HTTP/2 acceptance alongside first response and
completion. The trial failed the client screen before a separate acceptance
trace. Keep early headers, interactive producers, reset, fairness and
backpressure controls.

## Replay

From the repository root with Python 3.12, check the saved data in seconds.

```sh
d=docs/evidence/rx-10j
python3 -B "$d/test_budget.py"
python3 -B "$d/trace.py" "$d/charge.json.gz"
python3 -B "$d/compare.py" "$d/paired.json.gz"
```

For a new Linux capture, use the pinned commit with Rust 1.100.0, protoc
35.1 and the locked dependencies cached. Only instrument a private copy.
The probe assumes one connection. Timing always uses uninstrumented builds.

```bash
set -euo pipefail
d="$PWD/docs/evidence/rx-10j"
out=$(mktemp -d)
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
mkdir "$out/base-src"
git archive ee944ee9643b57af38020c7d9d5afebb8cc7d3cf Cargo.toml Cargo.lock README.md \
    build.rs src vendor pbrs-grpc proto rpc-bench protobuf-tonic \
    examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/base-src"
python3 -B "$d/prepare.py" "$out/obs-src"
for arm in base obs cand; do
    tree="$arm-src"
    if [[ $arm == cand ]]; then
        tree=base-src
        patch -p1 -d "$out/$tree" < "$d/candidate.patch"
    fi
    cargo build --locked --offline --release --no-default-features \
        --manifest-path "$out/$tree/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
taskset -c 0-3 python3 -B "$d/trace.py" "$out/charge.json.gz" --capture "$out/base" "$out/obs"
taskset -c 0-3 python3 -B "$d/compare.py" "$out/paired.json.gz" --capture "$out/base" "$out/cand"
for arm in base cand; do
    TOKIO_WORKER_THREADS=2 taskset -c 0-3 "$out/$arm" fairness \
        --scenario rpc-bench/scenarios/fairness.json --smoke --output "$out/$arm-fair.json"
done
cd "$out/base-src"
patch -p1 < "$d/tests.patch"
cargo test --offline --locked -p pbrs-grpc --lib stream::tests
cargo test --offline --locked -p pbrs-grpc --test sv09_streaming \
    --test server_deadline_extended --test server_terminal_accounting
cargo test --offline --locked -p pbrs-grpc --test resource_bounds -- \
    test_competing_small_rpcs_progress_under_bulk_stream_load test_mixed_bulk_slow_idle_reset_fairness
```
