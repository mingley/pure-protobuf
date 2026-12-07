# Retry throttling across resolver updates

This screen informed the implementation that preserves a channel’s depleted retry budget when a resolver changes its capacity or refund rate. It measures the token-bucket operations used by the native client. End-to-end RPC latency, throughput and allocations require separate measurements.

The first prototype used a mutex after a configuration change. With four concurrent callers, one terminal debit and credit took 3.48× the baseline process CPU. Median sampled p99 cost rose from 701 ns to 16,575 ns. Packing the ordinary milli-token balance, capacity and refund rate into a single atomic word removed most of that cost. The one-worker public API retained measurable overhead. [Mutex observations](records/guarded-four/raw.csv) · [Packed observations](records/packed-four/raw.csv)

## Measurements

The numbers are median **candidate / reference** ratios of paired process measurements. A CPU or p99 ratio above 1 means higher cost. The public cycle calls the actual async `RetryThrottler::on_failure`, `on_success` and `retry_allowed`. The terminal cycle calls the synchronous `CallRetryThrottle::failure_allows_retry` and `success` used by the receive path. Every worker debits before crediting, with the balance above half throughout. The terminal cycle excludes RPC framing, parsing, pool admission and network I/O. [Rust probe](main.rs)

| Comparison and measured state | Callers | CPU per cycle | Wall per cycle | Sampled p99 | Blocks |
| --- | ---: | ---: | ---: | ---: | ---: |
| Post-change mutex vs baseline, current terminal handle | 1 | 2.318× | 2.313× | 1.525× | 8 |
| Post-change mutex vs baseline, current terminal handle | 4 | 3.482× | 3.411× | 23.963× | 8 |
| Post-change atomic word vs baseline, current terminal handle | 1 | 1.044× | 1.040× | 1.025× | 8 |
| Post-change atomic word vs baseline, current terminal handle | 4 | 0.902× | 0.919× | 1.040× | 8 |
| Post-change atomic word vs baseline, old terminal handle | 4 | 0.969× | 0.995× | 1.041× | 8 |
| Pack at initialization vs pack on first change, fixed terminal | 4 | 0.875× | 0.882× | 0.863× | 12 |
| Specialized updates vs baseline, fixed public cycle | 1 | 1.078× | 1.080× | 0.977× | 12 |
| Specialized updates vs baseline, fixed terminal | 1 | 0.947× | 0.947× | 1.025× | 12 |
| Specialized updates vs baseline, fixed public cycle | 4 | 1.054× | 0.994× | 1.068× | 12 |
| Specialized updates vs baseline, fixed terminal | 4 | 0.961× | 0.981× | 1.007× | 12 |

Initializing the atomic word lowered fixed four-caller terminal CPU in 10 of 12 pairs, with an interquartile range of 0.836–0.923×. Forced inlining removed six out-of-line calls to the update routine in the probe. Relative to initialization alone, it lowered single-caller public CPU to 0.950× and terminal CPU to 0.918×. Four-caller terminal CPU was 1.012×, with an interquartile range of 0.987–1.093×. Four-caller public p99 was noisy and rose to 1.385× in that comparison. The raw CSVs retain the losses and changes in cgroup CPU throttling. Excluding the affected pair in the four-caller post-change atomic comparison shifts the CPU ratio from 0.902× to 0.935×. [Initialization screen](records/alternate-four/raw.csv) · [Specialization, one caller](records/forced-one/raw.csv) · [Specialization, four callers](records/forced-four/raw.csv)

The specialization screen used the complete module with SHA-256 `5cd0a9fed9ccdf8b5236ec3b8e68286b34b7328069723200215d0dc6288d3219`. The final implementation revised two rescaling cases and the half-threshold expression after that capture. Its module SHA-256 is `15648262a9a85c3b62a47ca34462fd57cc1830b35cfb732c70c2460f9d3e3ab7`. The timing rows describe the recorded intermediate sources. The final revision has separate correctness tests. [Final implementation](https://github.com/mingley/pure-protobuf/commit/5a14e6159420380f1170ac9f353a29c705faaa82) · [Source and binary hashes](provenance.json)

## Workload and records

Each process ran on one Linux x86-64 host, an AMD EPYC 9V74 with five visible CPUs and a four-CPU cgroup quota. One or four pinned OS threads each owned a current-thread Tokio runtime. The four-caller public workload includes mutex handoff between those runtimes. Runtime creation, service config parsing, selection of the per-call status mask, compilation and warmup finished before timing. Barriers bounded a monotonic wall interval and a process-CPU interval. The probe verified every admission and the final token balance.

The fixed case starts full at 512 tokens. The updated case migrates a full bucket from 256 to 512 and uses the latest handle. The stale case uses a handle captured before that same update. Every case credits exactly one token per successful operation. The baseline retains its old handle’s capacity of 256 after replacement, while the continuity implementations settle against the current 512-token balance. Attempt counts and admission results remain equal. Resolver update latency and rare finer-than-millitoken inputs were outside the timed workloads.

Each block rotated cell order. Two-version runs alternated version order. Three-version runs visited all six orders twice over 12 blocks. One public worker performed 98,304 cycles per row, and one terminal worker performed 262,144. With four workers, each performed 2,048 public or 65,536 terminal cycles. The probe sampled one interaction in 128, or one in 32 for four-caller public work. Each run reports nearest-rank p50, p95 and p99 for its samples. The table reports paired ratios of these per-block percentiles. The data comprise 960 rows across the eight captures. [Capture configuration and raw CSVs](records)

The runtime variants have the following replay names.

| Name | Source |
| --- | --- |
| `baseline` | Original full-bucket replacement at commit `ed631498399144cceff581e0c3112f9faa493771` |
| `guarded` | Mutex-protected balance after a resolver change |
| `packed` | Atomic milli-token state after a resolver change |
| `alwayspacked` | Atomic state from initialization for ordinary milli-token settings |
| `forced` | Initialization plus specialization of debit, credit and read |

## Resolver and numeric regressions

At `5a14e6159420380f1170ac9f353a29c705faaa82` the generated Greeter client
receives service config from a scripted DNS resolver while a server stream
is outstanding. Before the change, two failure probes reached the server
three times each. Both now reach it once. The tests also check capacity
increases and decreases, a changed credit ratio, an old method's qualifying
failure and an independently connected channel. [Public DNS and RPC tests](../../../pbrs-grpc/tests/service_config.rs)

The observed fraction can sit closer to a milli-token boundary than a
single floating-point product can resolve. The Rust conversion at the same
commit matched a Python rational oracle in 41,602 cases, including
subnormals and one representable step above and below boundary values. The
initial floor needed an upward correction in 31 cases and a downward
correction in 4,203. From the repository root run
`python3 docs/evidence/grpc-a6-resolver-throttle-20261207/rescale.py` with
`rustc` on PATH. [Conversion replay](rescale.py)

## Replay

Python 3.11 or newer, Git, GNU patch and Rust 1.100.0 are sufficient to reconstruct all sources and run the Linux probe. The first commands only verify checksums, reconstruct the five complete measured modules from the baseline Git blob plus intermediate patches, and summarize the recorded data.

```sh
repo=$(git rev-parse --show-toplevel)
packet="$repo/docs/evidence/grpc-a6-resolver-throttle-20261207"
work=$(mktemp -d)
(cd "$packet" && sha256sum -c SHA256SUMS)
python3 "$packet/replay.py" --repo "$repo" --work "$work" \
  --mode prepare baseline guarded packed alwayspacked forced
python3 "$packet/compare.py" forced baseline \
  "$packet/records/forced-one" "$packet/records/forced-four"
```

The portable Cargo build uses the supplied lockfile and links the same checkout’s public status types into every stage. The exact throttle source comes from the selected stage. Use a checkout at the baseline commit for the public types when replaying historical observations with a newer tree. The first Cargo build can compile dependencies; subsequent stages share a target directory. Add `--offline` when the dependencies are cached. Linux CPU numbers below are examples and must belong to the host’s allowed cpuset. The capture creates a fresh output directory.

```sh
python3 "$packet/replay.py" --repo "$repo" --types-tree "$repo" --work "$work" \
  --mode cargo baseline alwayspacked forced
"$work/build/forced/probe" verify terminal fixed 2 64 16 8
taskset -c 2 python3 "$packet/capture.py" --build-root "$work/build" \
  --baseline baseline --also alwayspacked --candidate forced --states fixed \
  --cpus 2 --rounds 12 --output "$work/repeat-one"
python3 "$packet/compare.py" forced baseline "$work/repeat-one"
```

The original captures used rustc directly against existing optimized dependency rlibs. With the same rustc and cache layout, `--mode cached-rustc --rlib-cache PATH` verifies the dependency hashes and reproduces that link. The forced-stage executable rebuilt byte-for-byte in this mode. The portable Cargo lock was validated with offline, locked metadata resolution. [Replay program](replay.py) · [Locked dependencies](Cargo.lock) · [Compiler and dependency fingerprints](provenance.json)
