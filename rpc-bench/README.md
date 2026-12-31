# `rpc-bench`: gRPC benchmark harness and QPS worker

`rpc-bench` provides a gRPC benchmark worker and separate-process load tools
for measuring throughput, latency, CPU, and memory. For a quick smoke run from the repo
root, use `./scripts/grpc-qps-interop.sh --scenario=protobuf_unary_ping_pong_empty --warmup=1 --duration=2`.
Read `target/qps-logs/<timestamp>_<pid>/summary.json` first, then inspect the
raw result and process logs when a cell fails or looks noisy.

It implements parts of the
[benchmark contract](../docs/benchmark-contract.md):

- **Tracks offered load.** Open-loop Poisson and constant-paced arrivals track
  scheduling lag. [Run `load-control` without a peer](#is-the-generator-late-before-doing-any-rpc-work)
  to check the scheduler. `load` reports schedule-relative end-to-end
  latency. A successful exit alone cannot rule out generator saturation.
  The WorkerService histogram still
  reports dispatch-relative service time for upstream compatibility. Native
  `QPS_ACCOUNTING` log records separately export schedule-relative latency and
  atomic offered/dispatched/completed/rejected/timed-out/unfinished counters.
- **Separates endpoint resources.** Runs in separate processes can attribute
  client/server CPU and resident set size (RSS). The `load` report also carries
  queue/scheduling delay; not every upstream driver exports every metric.
- **Keeps histogram fidelity.** HDR latency histograms match upstream
  `grpc/support/histogram.c` exponential buckets.
- **Uses the real schema.** The harness consumes and emits official
  `grpc.testing` protobuf structures over gRPC. It does not hide unsupported
  fields behind adapters.

For local `smoke` and `client` results, see [how to read streaming
rates](../docs/benchmarks/running.md#read-streaming-results). Each stream
is one RPC. The CLI also reports messages or round trips per second.

## Load runs

For a source-pinned release build, run from a clean checkout:

```sh
bench_output=$(mktemp -d)
python3 scripts/build-rpc-bench.py --source "$(git rev-parse HEAD)" --output "$bench_output/build"
python3 scripts/grpc-load-smoke.py --binary "$bench_output/build/rpc-bench" \
  --build-record "$bench_output/build/build.json" --allocation-counts \
  --context-switches --rpc-count=20 --duration=60 --output "$bench_output/results"
```

The builder retains Cargo output and tool versions, checks the source and
lockfiles before and after compilation, and copies the executable out of the
build cache. The matrix checks that record before and after execution. A
prebuilt binary without a matching record remains `source_verified=false`.
The default build enables allocation counters. For CPU or latency diagnostics,
use a separate build with `--no-allocation-counts` and omit the runner's
`--allocation-counts` and `--context-switches` flags. The record checks the
Cargo command and benchmark package's resolved artifact features; allocator
snapshots require an instrumented build. The runner retains and hashes its
verifier. Place outputs outside the checkout or under an ignored directory.

The package feature list does not account for custom Rust flags, compiler
wrappers or dependency feature unification. Inspect those inputs and the
dependency graph before comparison; the record alone does not prove the
executable has no allocation instrumentation. The no-counter builder must be
present in the checkout being built. Older checkouts with the legacy builder
can produce only instrumented records, which the current driver can validate.

On 64-bit Linux, `--context-switches` records voluntary and involuntary
switches with `getrusage(RUSAGE_SELF)` for each endpoint. Counts include all
threads, including exited threads, over the process lifetime. They include setup
and teardown work before the snapshot. Missing or unsupported counters fail
the capture. These OS events do not measure Tokio task wakeups or syscalls.
Scheduling affects the counts; a single N/2N pair supplies no noise estimate.

`--strace=/usr/bin/strace` records syscall counts for each endpoint through
exit, including worker threads that have exited. Error returns are included
in the call count. The runner checks each summary against its per-syscall
rows and rejects missing or inconsistent totals. Run strace and Callgrind
separately. Ptrace changes timing and scheduling, and the tracer's CPU is
outside the endpoint CPU window; these captures do not measure native latency.

A newer driver can use an existing frozen build with
`--source-checkout=/path/to/clean/benchmark-checkout` and its `--build-record`.
The checkout must still match the build's commit, tree, and lockfiles. Reports
record the benchmark source separately from the driver's commit, dirty state,
script hash, and saved script. `source.patch` captures tracked edits in the
measured checkout, while `harness.patch` captures tracked edits in the driver.
The report hashes both patches. Each is a net tracked worktree diff from HEAD;
it omits index staging state, untracked files and dirty submodule contents.
Git index flags and configuration can hide tracked changes, so the patches do
not attest every checkout byte. Patch and Git status snapshots are sequential,
so concurrent driver edits may be absent from the saved patch. Other files in
the driver checkout are not checked for changes during a run. Verified source checkouts must not have
`assume-unchanged` or `skip-worktree` entries, including those from typical
sparse checkouts. Use a full checkout with those index flags cleared.
All known output files inside a verified source checkout must be Git-ignored;
the runner checks them before cells start and revalidates the source afterwards.
Unexpected tool files or concurrent changes can still fail the run. Both the
executable and driver script are checked for changes during the run.

For `scripts/grpc-counter-campaign.py`, put output outside the source checkout.
It does not preflight all campaign output paths; unignored files inside the
source can cause revalidation to fail after cells have started.

`load-server` and `load` run separate endpoints. Both native and tonic support
pbrs and prost messages, all four RPC shapes, pipelined bidi, and identity or
gzip compression. The benchmark sets gzip level 6 to match tonic. TLS endpoints
use TLS 1.3 with AES-128-GCM and verify the CA and server name. Use the same codec to
compare transport costs, and tonic/prost to compare complete implementations.

`load` saves its metrics before returning exit code 1 for failed, timed-out,
rejected, unfinished, or empty runs. Exit code 2 means invalid CLI options.
Reports include offered, dispatched, completed, successful, failed,
unstarted, and unfinished counts. Timeouts are a subset of failures;
unfinished calls are included in failures but have not completed. Queue
rejections are included in unstarted calls. Invalid timing values fail
parsing instead of panicking.

The Linux matrix covers all native/tonic and pbrs/prost endpoint pairs,
five call shapes, four payload sizes, plaintext/TLS, and identity/gzip.
Use `--load-levels=1:1,1:16` to check both single-call and multiplexed loads.

The output contains endpoint logs, terminal accounting, CPU counters, sampled
RSS, commands, order seed, and a binary digest. It tests workload completion;
it leaves performance qualification false. CPU windows include connection
setup, and the client counter includes process startup. Per-side steady-state
instructions and allocations, higher concurrency, dedicated-host timing,
and the production soak remain separate checks.

## What is ready, and what is still missing

The [SB-10 records](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/qps-sb10.md) show official async scenarios
running against native, Go, and C++ workers. These are compatibility and local
performance diagnostics. The native worker rejects synchronous and generic
byte-buffer modes explicitly.

[SB-21](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb21-claims-scenarios.md) adds longer open-loop
scenario definitions, native worker accounting, and seeded per-repeat scenario
and peer order (`--repeats=5 --order-seed=210021`). `--claim-check` requires
independent accounting and schedule-relative histograms over the actual mark
window; reference clients without equivalent exports fail this check. A
qualified campaign still needs matched peer settings, controlled hosts, and
the full benchmark contract. QPS-only C++ driver output by itself cannot
establish a latency or CPU claim. See the
[scoreboard](../docs/scoreboard.md) before using a result as a ranking.

## 1. Pinned Upstream Specifications and Peers

All official scenarios, driver control protocols, and reference peers are pinned
to reviewed upstream releases:

| Component | Upstream Repository / Artifact | Pinned Commit / Version | Description |
|---|---|---|---|
| **Official C++ Peer & Driver** | [`grpc/grpc`](https://github.com/grpc/grpc) | [`d1487957db6658bc532b72871775148229836627`](https://github.com/grpc/grpc/tree/d1487957db6658bc532b72871775148229836627) (v1.84.0) | Official `qps_json_driver` and `qps_worker` |
| **Official Go Reference Peer** | [`google.golang.org/grpc`](https://github.com/grpc/grpc-go) | [`dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef`](https://github.com/grpc/grpc-go/tree/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef) (v1.85.0-dev) | Official Go benchmark worker (`google.golang.org/grpc/benchmark/worker`) |
| **Native Rust Worker** | `pbrs-rpc-bench` | in-tree (`pure-protobuf`) | Native `WorkerService` and `BenchmarkService` |
| **Official Scenario Definitions** | [`rpc-bench/scenarios/official.json`](scenarios/official.json) | official gRPC `Scenario` schema | Pinned official QPS benchmark scenarios |

---

## 2. Official QPS Benchmark Scenarios (`scenarios/official.json`)

QPS means queries per second. The scenarios file
[`rpc-bench/scenarios/official.json`](scenarios/official.json) defines official
gRPC QPS scenarios conforming to `grpc.testing.Scenario` and
`grpc.testing.Scenarios` from `grpc/testing/control.proto`:

| Scenario Identifier | RPC Type | Payload | Concurrency | Load Model | Description |
|---|---|---|---|---|---|
| `protobuf_unary_ping_pong_empty` | `UNARY` | 0 B req / 0 B resp | 1 channel / 1 RPC | Closed-loop | Baseline unary framing and scheduling overhead |
| `protobuf_unary_ping_pong_1kb` | `UNARY` | 1 KiB req / 1 KiB resp | 1 channel / 1 RPC | Closed-loop | Typical microservice payload round-trip |
| `protobuf_unary_ping_pong_64kb` | `UNARY` | 64 KiB req / 64 KiB resp | 1 channel / 1 RPC | Closed-loop | Medium payload buffer chunking and transport flow |
| `protobuf_streaming_ping_pong_empty` | `STREAMING` | 0 B req / 0 B resp | 1 channel / 1 stream | Closed-loop | Bidi streaming lockstep ping-pong |
| `protobuf_streaming_ping_pong_1kb` | `STREAMING` | 1 KiB req / 1 KiB resp | 1 channel / 1 stream | Closed-loop | Bidi streaming 1 KiB payload message stream |
| `protobuf_unary_qps_unconstrained_100rpcs` | `UNARY` | 1 KiB req / 1 KiB resp | 1 channel / 100 RPCs | Closed-loop | Saturated channel multiplexing and pipeline concurrency |
| `protobuf_unary_poisson_5000qps` | `UNARY` | 1 KiB req / 1 KiB resp | 1 channel / 64 RPCs | Poisson (5,000 QPS) | Open-loop offered load verifying steady-state tail latency |
| `cpp_protobuf_async_unary_ping_pong_insecure` | `UNARY` | 0 B req / 0 B resp | 1 channel / 1 RPC | Closed-loop | Upstream C++ alias for unary ping-pong |
| `cpp_protobuf_async_streaming_ping_pong_insecure` | `STREAMING` | 0 B req / 0 B resp | 1 channel / 1 stream | Closed-loop | Upstream C++ alias for streaming ping-pong |
| `go_protobuf_sync_unary_ping_pong_insecure` | `UNARY` | 0 B req / 0 B resp | 1 channel / 1 RPC | Closed-loop | Upstream Go alias for synchronous unary ping-pong |
| `go_protobuf_sync_streaming_ping_pong_insecure` | `STREAMING` | 0 B req / 0 B resp | 1 channel / 1 stream | Closed-loop | Upstream Go alias for synchronous streaming ping-pong |

---

## 3. Local Reproducible Invocation

The runner script [`scripts/grpc-qps-interop.sh`](../scripts/grpc-qps-interop.sh)
starts workers, drives scenarios, and writes logs with process isolation and
error recovery.
It defaults to the shared repository `target/` cache with at most two Cargo
build jobs. Every non-`--skip-build` invocation runs Cargo's incremental
`--locked --release` build, even when a worker binary already exists, so a
stale executable is not labeled as current source. Override `CARGO_TARGET_DIR`
to use another existing cache; `CARGO_BUILD_JOBS=1` is respected and larger
values are capped at two. `--skip-build` is for diagnostic runs with an
existing binary: its summary records `native.source_sha: null` and
`native.source_verified: false` rather than attributing the prebuilt binary
to the checkout.

### Quick Start: Dry Run

Inspect the planned execution matrix, scenario configurations, and pinned
dependencies without spawning processes:
```bash
./scripts/grpc-qps-interop.sh --dry-run
```

### Fast Smoke Test

Run one official scenario with short warmup and benchmark durations:
```bash
./scripts/grpc-qps-interop.sh --scenario=protobuf_unary_ping_pong_empty --warmup=1 --duration=2
```

### Mixed-Peer Direction Execution

Run specific peer directions to evaluate client and server efficiency:

```bash
# 1. Native pair (Native Client -> Native Server):
./scripts/grpc-qps-interop.sh --mode=native_pair --scenario=protobuf_unary_ping_pong_empty

# 2. Native client against Reference Go server:
./scripts/grpc-qps-interop.sh --mode=native_client_to_ref_server --scenario=protobuf_unary_ping_pong_empty

# 3. Reference Go client against Native server:
./scripts/grpc-qps-interop.sh --mode=ref_client_to_native_server --scenario=protobuf_unary_ping_pong_empty
```

### Full Matrix Execution

Run the checked-in scenario suite across all three primary directions:
```bash
./scripts/grpc-qps-interop.sh
```

This includes the two synchronous Go aliases, which the native async worker
does not support. Their explicit failures make the full request incomplete;
select the supported async scenarios for a passing smoke check. Do not count
an unsupported scenario as a peer performance loss.

### Driving with Upstream C++ `qps_json_driver`
After `scripts/grpc-interop-cpp.sh` fetches and builds the pinned C++ interop
peer, build the upstream QPS target from that same checked-out commit:

```bash
cmake --build target/interop-cpp-build --parallel 4 --target qps_json_driver
./scripts/grpc-qps-interop.sh --driver=target/interop-cpp-build/qps_json_driver \
  --mode=all --ref-peer=go --scenario=protobuf_unary_ping_pong_empty --warmup=1 --duration=2
```

The upstream C++ driver accepts only its own `--scenarios_file` and
`--json_file_out` flags. The script writes a single-scenario copy with the
requested timing overrides, and fails if a selected scenario or peer fails.
That C++ version's `--json_file_out` contains **QPS only**, not a complete
`ScenarioResult`; its full reporter output is retained in `*-driver.log`.
The integrated Go driver instead emits the complete wire-compatible
`ScenarioResult` below and rejects unknown scenario options. Neither short
local smoke run establishes the paired, dedicated-host performance gate.

---

## 4. Architecture and Control Flow

```
                     +---------------------------------------+
                     |        Official QPS Driver            |
                     | (qps_json_driver / integrated driver) |
                     +---------------------------------------+
                           /                           \
         RunServer(ServerArgs)                       RunClient(ClientArgs)
         ServerStatus                                ClientStatus
         Mark(reset=true/false)                      Mark(reset=true/false)
                         /                               \
                        v                                 v
         +-----------------------------+   gRPC traffic   +-----------------------------+
         |     Server Worker           | <==============> |     Client Worker           |
         | (rpc-bench worker / go/cpp) |                  | (rpc-bench worker / go/cpp) |
         |   spawns BenchmarkService   |                  |    spawns LoadGenerator     |
         +-----------------------------+                  +-----------------------------+
```

### Key Components

- **`src/worker_server.rs`**: Implements `WorkerService.RunServer` and `CoreCount`. Handles `ServerConfig` setup on ephemeral ports, spawns an isolated benchmark server with graceful shutdown triggers, captures resource snapshots via `resources.rs`, and reports CPU/elapsed deltas on `Mark` signals.
- **`src/worker_client.rs`**: Implements `WorkerService.RunClient`. Connects to target servers, configures `LoadGenerator` under closed-loop or Poisson distributions, tracks latencies in exponential `Histogram` buckets, records status code distributions, and responds with `ClientStatus` on `Mark` requests.
- **`src/benchmark_service.rs`**: Implements `grpc.testing.BenchmarkService` procedures (`UnaryCall`, `StreamingCall`, `StreamingFromClient`, `StreamingFromServer`, `StreamingBothWays`).
- **`src/load.rs`**: High-performance load engine supporting bounded in-flight queuing, open-loop Poisson arrival intervals, and scheduling lag measurements.
- **`src/resources.rs`**: Cross-platform process resource inspection using `getrusage` and Mach on macOS, and `getrusage` plus `/proc` on Linux to record user/system CPU seconds and resident RSS (not virtual address-space `VmPeak`).

The native WorkerService enforces a local cap of 64 client channels, 256
configured in-flight RPCs, and 65,536 histogram buckets before it dials or
allocates work. Local Poisson admission rejections appear as
`RESOURCE_EXHAUSTED` result counts, not synthetic latency samples. Its
long-lived control stream uses bounded histogram/status counters rather than
retaining every raw load-generator sample. These policies preserve the
checked scenarios (at most one channel and 100 outstanding RPCs); see the
[worker contract](../docs/benchmark-contract.md) for limits and qualification
boundaries.

The QPS runner uses an explicitly labeled **overlaid pinned grpc-go benchmark
client** for Poisson reference-client cells. It offers one aggregate arrival
schedule at the scenario rate, with the native seed and configured slot cap,
and exports the same completion-mark counter and scheduled-send latency oracle.
Each streaming arrival opens a stream and exchanges one request/reply, matching
the native worker. Go reference servers and closed-loop clients use the original
pinned worker. The runner records source/overlay/binary hashes, passes the actual
prepared warmup/measurement durations to the driver and rejects mismatched
effective metadata. See [SB-21 evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb21-claims-scenarios.md)
for historical failures and qualification limits.

### Async thread controls

`async_server_threads` / `async_client_threads` are honored as explicit
Tokio worker counts, not just accepted:

- `0` (or absent) runs the benchmark server / load generator inline on
  the shared worker runtime.
- A positive count up to 1024 spawns a dedicated multi-thread runtime
  with exactly that many workers (`qps-bench-server` /
  `qps-bench-client` threads); channel connects and the serve loop run
  there so I/O registers with the polling runtime. The control-plane
  stream stays on the shared runtime.
- Negative counts fail `INVALID_ARGUMENT`; counts above 1024 fail
  `RESOURCE_EXHAUSTED` — both before bind/dial.

The effective mapping is echoed to the worker log retained with every
run (`RunServer port=…: async_server_threads=2 -> dedicated 2-worker
Tokio runtime`). `SYNC_CLIENT` / `SYNC_SERVER` stay explicitly
unsupported, as do security params, core pinning, `threads_per_cq`,
channel args and the other controls the worker cannot faithfully
implement; they fail before bind/dial, never silently ignored.

---

## 5. RT-07 Mixed-Load Diagnostic

From the repository root, run the single supported native/native fairness
cell (the short smoke override changes duration, warmup and unary offered QPS):

```bash
CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$PWD/target" \
  cargo run --manifest-path rpc-bench/Cargo.toml -- fairness \
  --scenario rpc-bench/scenarios/fairness.json --smoke \
  --output target/rt07-smoke.json
```

Omit `--smoke` to use the scenario's 15-second warmup and 60-second
measurement. `--require-qualified` writes the report and then exits nonzero
while any qualification field or peer comparison is unavailable; **neither
mode qualifies RT-07 today**. This command runs a separate native server
process with the configured connection, RPC and byte limits, and two client
classes on separate connections: repeating finite 64 × 64 KiB streams and
scheduled Poisson 128-byte unary probes. The report retains per-class raw
latency/scheduling samples, canonical status and queue-overflow counts, actual
client pool waits, client/server CPU and RSS, real sampled byte-budget
allocations, post-drain accounting and observed call overlap. A failed
resource capture or incomplete accounting fails the run, not a zero-filled
report. The configured request sizes are protobuf payload-body bytes; each
bulk request also carries 64 response-parameter entries. Peak RSS is a
process-lifetime high-water mark, including warmup.

`qualification.qualified` is always `false` for this diagnostic. The
`unsupported_metrics` map explains every required `null`: client pool wait
is not the entire outbound-to-TCP or server queue, the transport has no
public active-permit or exact byte-budget peak gauge (the sampled peaks are
**lower bounds**), and bulk calls use fixed concurrent workers rather than
scheduled arrivals. A successful post-drain probe is not a permit count.
Unstarted `QUEUE_OVERFLOW` lacks a valid latency sample, so the small-class
p99 is `null` if any overflow occurs; early non-timeout transport failures
also force per-class p99 to `null` rather than flattering a latency tail.
The other five `fairness.json` cells,
reference peers, dedicated hosts and randomized paired runs remain open.

---

## 6. Artifacts and Local Proof

The QPS runner saves each run in `target/qps-logs/<timestamp>_<pid>/`:

1. **`summary.json`**: Tabular benchmark execution results containing scenario name,
   peer direction, status and the metrics the selected driver actually exports.
   It records the driver's binary path, SHA-256, kind and pinned source revision,
   plus the native worker binary digest, source SHA and dirty-worktree marker.
   Mixed-peer runs also record the reference worker binary digest and pinned
   source; a cached Go worker with the wrong embedded grpc-go module is refused.
   Upstream C++ exports QPS only; its p50/p99 and CPU table cells are `N/A`,
   never inferred from QPS.
2. **`*-result.json`** (integrated Go driver only): Complete raw `grpc.testing.ScenarioResult` protobuf messages serialized to JSON via standard `protojson`. Contains:
   - Full HDR `latencies` histogram data (`bucket`, `min_seen`, `max_seen`, `sum`, `sum_of_squares`, `count`).
   - Server and client `ServerStats` and `ClientStats`.
   - `ScenarioResultSummary` (`qps`, `qps_per_server_core`, `latency_50`..`latency_999`, `server_user_time`, `client_user_time`, etc.).
   - Per-worker exit status and error code distributions (`request_results`).
   The upstream C++ driver's corresponding `*-driver-metrics.json` contains
   only `qps`; it must not be treated as a substitute for these raw metrics.
3. **`*-server.log` & `*-client.log`**: Standard output and error logs from each worker process.
4. **`*-driver.log`**: Driver control stream logs and step-by-step mark transitions.
5. **`execution-plan.json`**: Seed, repeat count and independently shuffled
   scenario/peer order for every repeat. Repeated runs use `repeat-N/` directories
   so their raw artifacts cannot overwrite each other.
6. **`*-accounting.json`**: Independent accounting proof for a native client,
   including service and scheduled-send histograms. Counters obey
   `offered = dispatched + rejected`,
   `incoming_in_flight + dispatched = completed + unfinished`, and
   `completed = successful + failed`; timeouts are a subset of failures.
   Marks retain carry-in across resets and have zero drain. Missing independent
   evidence is explicit for diagnostic reference runs and fails `--claim-check`.
   The proof always leaves `claim_eligible` false: accounting alone does not
   establish a benchmark-contract performance claim.

The worker and driver can run over loopback. Local adapter checks need no
cloud deployment, BigQuery credentials, or external uploads.

## Matched native and tonic load runs

`load` and `load-server` accept `--transport=native|tonic` and
`--codec=pbrs|prost`. Native prost uses the public generated stubs and codec,
with the same prost messages used by tonic. The five shapes are `unary`,
`server_stream`, `client_stream`, `bidi` (lockstep), and `bidi_pipelined`.
Both bidi shapes send the requested upload body. Load TLS uses TLS 1.3,
AES-128-GCM and h2 on both transports, with CA and server-name verification.

`--rpc-count=N` requires exactly N successful RPCs. A partial run saves its
metrics and exits with failure. Fixed counts let instruction and allocation
measurements subtract setup using N and 2N runs.

### Check that both clients had the same work

For constant or Poisson load, `--duration-secs` limits the **scheduled**
arrival times. A call due exactly at the end is excluded. A constant schedule
starts at zero. A Poisson schedule starts after the first seeded gap. If you
also pass `--rpc-count`, scheduling stops when either limit is reached.

For example, the command below schedules 32 calls, one every 125 µs. To check
Tonic, replace `native` with `tonic`. This short loopback check tests the
schedule. Use separate processes and longer runs for latency comparisons.

```sh
cargo run --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench -- \
  load --transport=native --codec=prost --rate=8000 --duration-secs=0.004 \
  --warmup-rpcs=2 --output=offers.json
```

Check that `offered_rpcs` is 32 and equals `dispatched_rpcs` plus
`queue_overflows`. A late wake still attempts each due call using its
original timestamp. The normal in-flight limit still applies. After the
window closes the generator attempts up to 4,096 late calls, then drains
admitted calls. If work remains, the command exits with failure and
`first_unoffered_ns` gives the scheduled offset of the first missed call.
Discard that run even if every recorded call succeeded. The field is absent
on a complete schedule. [See the native and Tonic checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-schedule-window-20261213/README.md).

`throughput_qps` divides successful RPCs by elapsed seconds from the start
of the measured schedule through drain and task cleanup (`duration_nanos`).
Keep rejected offers in the success fraction. A high completion rate with
many rejections can miss the admission budget. Older open-loop reports through
`c756df6` stopped the clock before drain while counting successes during it.
Rebuild both peers and rerun when comparing rates, especially for short runs.
See the [four-reply client comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-client-four-reply-20261211/README.md)
for a worked example with rejected offers, scheduled latency and separate CPU
and allocation runs.

### Which calls held permits at the first rejection?

For a constant-rate `load` with `--shape=server_stream`, add
`--trace-offers=32 --trace-overflow --first-response-latency`.
The prefix covers the first 32 offers. Separately,
`offer_trace.first_overflow` records the calls holding permits at the
first rejection anywhere on the schedule, up to 4,096 in flight. It is
absent if all offers were admitted.

Times are nanoseconds from the start of the schedule. Compare each
holder's task start, first validated reply, finish and release with the
failed check's `offered_ns` and `checked_ns`. Events between these two
readings have uncertain order. A missing milestone means it was never
recorded. Tracing adds synchronization. Rerun without tracing to measure
latency.

### Is the generator late before doing any RPC work?

Run `load-control` on the same client host as `load`. Keep the release
binary, worker count, CPU placement, rate, task count, time window and
in-flight limit the same. This Linux example uses two Tokio workers on
CPU 1. Pick a CPU available on your machine.

```sh
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml --bin rpc-bench
bin="${CARGO_TARGET_DIR:-rpc-bench/target}/release/rpc-bench"
TOKIO_WORKER_THREADS=2 taskset -c 1 "$bin" load-control \
  --rate=8000 --rpc-count=4096 --max-in-flight=32 --duration-secs=15
```

The control schedules immediately ready tasks. It uses the normal timer,
permit checks, task spawning and cleanup without connecting to a peer.
Read `scheduling_lag_nanos` in the JSON on stdout. At 8,000/s each slot is
125,000 ns apart. If the median lag spans several slots here, inspect
generator timing before changing your server.

- Supply `--rate` and `--rpc-count` (1–1,000,000 tasks). Constant arrivals
  start at zero. For Poisson arrivals add `--distribution=poisson` and
  use the same `--seed` as the client. Defaults are 1,000 slots in flight
  and a two-second schedule.
- Check `offered_tasks` against `requested_tasks`. A non-null
  `first_unoffered_ns` marks an incomplete schedule. A short count,
  rejection or unfinished task saves the observed counts on stdout and
  exits with status 1. Invalid options exit with status 2.
- Compare the control with a separate untraced RPC run. Do not subtract
  one run's percentiles from another's. Only the RPC run can establish
  endpoint throughput or latency. See the [matched control and four-reply runs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-generator-control/README.md).

For a four-reply run, compare `scheduling_lag_nanos.p50` with
`e2e_latency_nanos.p50_nanos` from that same RPC report. If the first is
over a tenth of the second, [the generator is already saturated at the median](../docs/benchmark-contract.md#41-coordinated-omission-prevention).
Check lag p99 and rejected offers too. A good median alone cannot qualify
a transport comparison. The [paired pacing experiment](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-driver-pacing/README.md)
shows how to check the CPU cost of reducing lag.

### Diagnose rejected offers

Add `--trace-offers=N` to a constant-rate `load` client with `--output` or
`--json`. This example saves all 32 decisions. Each RPC has a five-second
timeout. The analysis uses a separate 5 ms diagnostic threshold.

```sh
cargo run --locked --release --manifest-path rpc-bench/Cargo.toml --bin rpc-bench -- \
  load --transport=native --codec=prost --rate=100 --max-in-flight=32 \
  --rpc-count=32 --warmup-rpcs=2 --trace-offers=32 --output=offers.json
python3 -B docs/evidence/grpc-offer-completion/replay.py --report offers.json
```

Look at `offer_trace.offers`. A `rejected` offer never started an RPC.
Use `admitted` for the decision. A permit can become available after the
`permits_before` snapshot. An `unfinished` call was admitted but did not
finish before cleanup. Its start can be null if it was never polled.
Neither outcome has a finish timestamp.

`offer_trace.rejections` covers **all** failed permit checks, even after
the first N offers. The counters sum to `queue_overflows`.

| Last successful permit acquisition | Group |
| --- | --- |
| Finished before the rejected call was due | `full_at_due` |
| Began after the rejected call was due | `admitted_after_due` |
| The two clock reads straddle or touch the due time | `admission_overlapped_due` |

Only the scheduler takes permits. A full queue at rejection therefore
stayed full since that last acquisition. A later acquisition shows the
scheduler was catching up. It cannot establish whether a slot was free
at the original due time.

Each group counts rejections when none, some or all of the tasks holding
permits had recorded their start. `concurrent_start` means the start count
changed around the permit check. Started tasks include client scheduling,
transport, server work, validation and cleanup. Use a separate untraced
run for timings.

### Was a slow call already late at dispatch?

The last three columns split **the same call** at the p99 rank. Add them
to recover `end_p99_ns`. All timestamps use nanoseconds from the start
of the measured schedule.

| Interval | Subtract these fields in one offer |
| --- | --- |
| Delay before the permit check | `offered_ns - scheduled_ns` |
| Admission, task creation and waiting for the first poll | `task_start_ns - offered_ns` |
| Client, network, peer and response validation after dispatch | `task_finish_ns - task_start_ns` |

`success`, `error` and `timeout` record the actual observed finish, even
when a client timer records the configured timeout in the histogram.
For a run with RPC failures, inspect the individual outcomes and
`status_errors`. The analysis above requires every admitted RPC to succeed,
a trace of every recorded offer and no `first_unoffered_ns` marker. It counts
queue rejections separately. [Check the intended count](#check-that-both-clients-had-the-same-work)
against your command as well. The report alone cannot establish that count.

Read `lag_p50_pct` before comparing clients. It divides median scheduling
lag across all offers by median completion latency. Above 10%, even the
median fails the [generator check](../docs/benchmark-contract.md#41-coordinated-omission-prevention).
A lower value alone cannot qualify a run.

The trace stores the first 1–4,096 decisions. `omitted` counts later offers,
which still contribute to normal totals. Leave tracing off for performance
comparisons because observation adds work. See the [four-reply example](../docs/evidence/grpc-offer-completion/README.md)
and [overload controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-offer-trace-20261211/README.md).

### Where does a streaming call wait?

Use the [four-reply wake check](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/rx-10b/README.md) to see
whether the native server, client request or response body needed another
poll. It compares generated native and Tonic clients against one native server
implementation, with a burst, a one-slot queue and a paced producer.
The probe runs only in the `copy-counts` test build. Keep that feature off for
timing comparisons.

To see what made each call wait, run the [queue and HTTP/2 check](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/rx-10c/README.md).
It separates producer waits, scheduling yields and send capacity on one or
four simultaneous calls. The script works in a temporary copy of the measured
revision.

### Warmup and first response

Use `load --warmup-rpcs=W` to complete W sequential RPCs on the connected
client before starting the measured schedule (default 0, maximum 10,000).
Each warmup call uses the selected shape, codec, payload checks and per-call
timeout. A failed warmup stops the run before measurement. With one connection,
all calls use the same channel. With a pool, normal client routing applies.
The JSON records `warmup_successful_rpcs` separately when W is positive.
`--rpc-count`, throughput, scheduling lag, latency and first-reply histograms
cover the measured phase only. Process-lifetime CPU and allocator counters
include startup and warmup. For per-measured-RPC resource estimates from those
counters, use matched N and 2N runs with the same W and divide the difference
by N. Keep W and the server response-channel depth equal across transports.

For Prost server-streaming calls, add `--first-response-latency` to observe
when the client receives the first decoded reply. Only valid replies are sampled. For example,
start `rpc-bench load-server --port=50051 --transport=native --codec=prost`,
then run the client in a second terminal:

```sh
rpc-bench load --server_addr=127.0.0.1:50051 --transport=native --codec=prost \
  --shape=server_stream --stream-msgs=4 --req-bytes=1024 --resp-bytes=1024 \
  --connections=1 --max-in-flight=8 --rpc-count=64 --duration-secs=10 \
  --first-response-latency --output=first-reply.json
```

To compare servers, restart the server with `--transport=tonic` and repeat
the same client command with a new output path. `first_response_latency_nanos`
and `e2e_latency_nanos` share the scheduled call start (including scheduling
lag in open-loop runs). The first timestamp is taken just before payload verification. The second ends
at RPC completion. A call that ends before its first valid reply
contributes no first-response sample. A later failure preserves the sample.
`first_response_samples` gives the observed count and the distribution is
null at zero. The opt-in uses one extra clock read and synchronized sample
per observed call. Use the same instrumentation on both sides of a comparison.

<a id="paced-server-streaming"></a>

The Prost load server accepts `--response-channel-depth=N` to set the number of
buffered application replies for `TestService/StreamingOutputCall` on either
native or Tonic. The default is 8 slots, and the accepted range is 1 through
64. Save the server's `READY response_channel_depth` field for each comparison.
This setting changes the server producer channel. Client concurrency and
HTTP/2 flow-control windows have their own settings.

Use `load-server --transport native --data-frame-budget 8388608` to
match the framing allowance that Tonic's pinned h2 0.4.19 selects for
a 16 MiB connection window. The native default is also half the
connection window, with a floor for its stream limit. The
optional `data_frame_budget` field on the `READY` line confirms an
explicit setting. This controls accounting for small DATA frames.
Flow-control windows and the send buffer have separate limits.

To measure a paced producer, add `--reply-gap-ms=20` to each
`load-server --codec=prost` command and keep the client command unchanged.
Both servers enqueue the first reply immediately.
After enqueueing each successful reply, the producer waits at least the
configured gap before constructing the next reply. A four-reply RPC at 20 ms
therefore includes three application pauses in its completion latency.
The default is zero (burst mode). The server accepts whole milliseconds from
0 through 1,000 and includes a nonzero `reply_gap_ms` in its `READY` line.
Keep that line with the client report and record the gap, reply count and
offered rate for each comparison. This option applies to the Prost
`TestService/StreamingOutputCall` benchmark on a separate server process.
The loopback regression observes the first and final replies for all four
native/Tonic client and server combinations. [TCP load-shape tests](tests/load_shapes.rs)

A 200 RPC/s screen compares first-reply and stream-completion latency,
scheduling lag and endpoint CPU with 0 and 10 ms between replies.
[Matched native and Tonic server results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-paced-replies-20261207/README.md)

Build with `--features allocation-counts` to print allocation operations and
requested bytes since entry into `main`. Reallocation counts as an allocation
of the requested new size. These totals include setup and instrumentation;
they do not measure retained memory. On Unix, `SIGUSR1` prints a server
snapshot. The allocator is shared with the decoder benchmark and its Miri test.

The separate-process runner supports repeats, connection/concurrency levels,
allocator snapshots, and optional Callgrind on both endpoints:

```sh
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml --features allocation-counts
python3 scripts/grpc-load-smoke.py --binary target/release/rpc-bench \
  --output target/load-matrix/run-001 --duration .25 \
  --load-levels 1:1,1:16 --repeats 3 --allocation-counts
```

Use `--rpc-count=64 --duration=60 --callgrind=/path/to/valgrind` for an
instruction capture, then repeat with twice the RPC count in a new output
directory. Callgrind CPU/RSS includes instrumentation and must not be compared
with native CPU/RSS. Retain every capture and compare each side against the
same peer. The runner reports diagnostic results; saturation, cold/idle
lifecycles, read-all corpora, wakeups, syscalls, and dedicated-host statistics
still need separate coverage.

`dominance-ledger.py` compares matched N/2N capture directories against the same
peer for each side. It retains losses with task IDs and marks missing or
nonpositive differentials unmeasured. Its default exit status is failure while
full coverage remains incomplete; `--allow-partial` explicitly selects a diagnostic.
When a capture includes the new patch hashes, the ledger rechecks the retained
patches and driver on readback. Both captures must either include patch evidence
or omit it. When present, their patch hashes and scope, driver commit, and
driver dirty status must match. Older reports and other v2 producers can lack
every new field, so a report with those fields removed cannot be distinguished
from one without them. The hashes detect ordinary retained-file drift; they are
not attestations.

```sh
python3 scripts/dominance-ledger.py --small target/load-N --large target/load-2N \
  --output target/dominance-diagnostic.json --allow-partial
```

Bidi clients send their first request before waiting for response headers.
This supports servers that read a request before returning a response stream.
A zero-message bidi call closes its request stream before waiting for headers.
