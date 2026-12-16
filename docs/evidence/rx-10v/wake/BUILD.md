# Reproducing the worker CPU samples

Run on Linux x86-64 from the repository root. The [RX-10q build](../../rx-10q/BUILD.md)
pins the release profile, Rust 1.100.0 and
[525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3).
Follow it to create `$out/build`. The [RX-10t client](../../rx-10t/reader/BUILD.md)
uses `$out/reads.so`. Reuse these files when available. To build the client
observer alone, run

```bash
set -euo pipefail
python3 -B docs/evidence/rx-10t/reader/read_probe.py "$out/reads.c"
cc -Wall -Wextra -Werror -O2 -fPIC -shared -pthread "$out/reads.c" -o "$out/reads.so"
```

Copy the prepared RX-10q observer source to a fresh directory. Keep
the original observer and stock executables unchanged. This extra build
touches only the copy and uses the same locked dependencies.

```bash
set -euo pipefail
d=docs/evidence/rx-10v/wake
w=$(mktemp -d)
cp -a "$out/build/obs-src" "$w/obs-src"
python3 -B "$d/instrument.py" "$w/obs-src"
RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$w/target" \
    cargo build -j1 --offline --locked --release --no-default-features \
    --manifest-path "$w/obs-src/rpc-bench/Cargo.toml"
cp "$w/target/release/rpc-bench" "$w/wake"
for name in smoke results repeat; do
    opts=()
    if [[ $name == smoke ]]; then opts+=(--smoke); fi
    taskset -c 0-3 python3 -B "$d/wake.py" capture "$out/build" "$out/reads.so" \
        "$w/wake" "$w/$name-raw.gz" "${opts[@]}"
    python3 -B "$d/wake.py" compact "$w/$name-raw.gz" "$w/$name.gz"
    python3 -B "$d/wake.py" report "$w/$name.gz"
done
```

The smoke test uses 128 RPCs in each of eight launches. Each capture
uses four blocks with 2,048 RPCs per launch. Each arm visits every block
position once. Each server starts first twice for each arm. The native
Prost client, compression, length checks, payload, concurrency and server
arguments follow [RX-10t](../../rx-10t/reader/README.md).

* `stock` and `repeat` use the same uninstrumented executable at both ends.
* `trace` uses the RX-10q observer at both ends, plus the server socket
  and client read probes from RX-10t.
* `wake` replaces just the server executable of `trace` for both transports.
  The added fields are empty on Tonic. Only pbrs has the instrumented
  depleted-budget gate. Identical timing on Tonic cannot be assumed.

Capture records the executable hashes, workers, CPU affinity and quota
counters. `launch_cpu_us` is the increment in Linux `getrusage(RUSAGE_CHILDREN)`
user plus system CPU across each client and server launch, in µs.
It includes process startup, shutdown and observer snapshot work. The
Python driver is excluded. Divide by successful calls to compare
whole-launch cost. This cannot isolate either endpoint's steady-state CPU.

Raw export checks every RPC against the [original joins](../../rx-10o/pair.py),
including native budget, tagged child identity, socket frames and client
reads. The compact files retain [RX-10t records](../../rx-10t/reader/reader.py)
plus **all** deferred stream IDs and their clocks for the new arm. Replay
checks the schedule, clock order, joins to the selected tail and sample
counts. Only the raw traces can revalidate every original frame and poll.

## What the clocks measure

The existing depleted service poll exit (field 32) and tagged wake dispatch
(field 22) both use `CLOCK_MONOTONIC_RAW`. At exit we reuse the existing
`CLOCK_THREAD_CPUTIME_ID` reading. At dispatch we add one. The extra
wall read before each CPU sample and the original marker after it
bracket the sample. Linux thread IDs identify workers. The exit thread
must match the enclosing connection poll. The repoll worker comes
from the poll enclosing field 33.

For a same-thread interval with positive separation, let E and W be
the exit and dispatch wall markers and e and w the corresponding earlier
reads. Divide the CPU increment by W − E. Dividing by W − e and w − E
shows sensitivity to clock placement. These bounds address sample order
alone. The clocks can differ in resolution and rate. Short waits may even
show a ratio above 100%. Preserve such values. Never difference readings
across threads. Two deferrals may cover the same worker activity, so
per-call ratios cannot be added to estimate utilization.

Thread CPU includes all work charged to that thread in the interval,
including other RPCs and observer work. The gap from wall time does
not distinguish waiting from preemption. A thread can move between
cores without changing its thread ID. The probe does not observe core
migration or attribute CPU to particular tasks.
