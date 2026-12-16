# Does a shorter server event interval improve streaming?

**Keep the default.** With eight response slots and no reply delay,
moving the native server from 61 to 16 changed median first-reply p99
from 702 to 1,155 µs in one run and from 876 to 710 µs in the repeat.
Neither server has a qualifying matched-rate comparison in both runs.
The [public endpoint numbers](../../benchmarks/README.md#grpc-with-the-same-codec)
remain on their original builds.

[Results for both servers](results.md) · [Prior wake traces](../rx-10u/deferred/README.md) · [Benchmark contract](../../benchmark-contract.md)

The [wake trace analysis](dispatch/README.md) found 118 waits out of
121 where the client started and completed a different RPC before the
handler’s wake. The captures lack the CPU timestamps needed to separate
worker execution from time off CPU.

The [worker CPU check](wake/README.md) found 965 deferred wakes on
the original worker. By the next handler poll, 525 had changed workers.
The new probes also moved p99. Keep the untraced control.

## What we measured

[5b2f316](https://github.com/mingley/pure-protobuf/commit/5b2f3166c91e3dd7dfc3a84182ac2d49013ee584)
with a [benchmark-only switch](patch.py), using the RPC benchmark lockfile.
Tokio 1.53.1 checks for external events after a configurable number of
scheduled tasks. The default arm leaves the builder untouched. Both
pbrs-grpc and Tonic 0.14.6 get the same two choices. No worker tracing,
offer tracing or production code changes. The same native client uses
Prost 0.14.4 in every launch.

Each launch starts a new server and client on loopback, two Tokio workers
per process on CPUs 2–3 and 0–1 respectively. One connection, eight calls
in flight, four replies per request, 1 KiB each way, plaintext, no compression.
Both ends check the full noise payload with seed 7. Compare one and eight
response slots with either no reply delay or 10 ms between replies. Four
counterbalanced blocks rotate the four server and interval combinations.
Each combination visits every position once per workload. Repeat the
entire sequence, keeping each capture separate.

- Fixed rate offered all 9,216 scheduled calls. Three burst launches
  overflowed the client queue. Native at interval 61 rejected 12 with
  one slot, native at 16 rejected six with eight slots and Tonic at 61
  rejected 12 with eight slots. All 9,186 dispatched calls succeeded.
  No timeouts, missed offers or unfinished calls.
- Burst launches schedule 128 calls at 500/s. All 61 complete launches
  missed even the median scheduling budget. Paced launches schedule
  16 calls at 50/s. In 59/64, maximum scheduling lag was at most 10% of
  that launch's completion p50. Every arm in each block must pass, with
  at most 2% goodput spread. Only the first one-slot paced run passed.
- Closed loop completed all 135,168 calls. Each launch had 2,048 burst
  calls or 64 paced calls. At one slot, the shorter interval gave
  0.961× and 0.920× paired native burst throughput. At eight slots the
  paired medians were 0.989× and 1.019×. These are achieved rates.
  [All four captures](SHA256SUMS) had zero additional cgroup throttles.

The host is shared. Affinity does not reserve cores. No launch reaches
10,000 calls. In particular, p99 on 16 offers is the maximum. The tables
give medians of launch percentiles. Child process CPU includes startup
and shutdown. Dispatch times, per-stream worker CPU, write boundaries
and cancellation attribution still need a separate traced repeat with
an uninstrumented control. This test cannot assign the tail to Tokio.

## Replay the saved results

Use Python 3.11+ from the repository root. The summary checks the pinned
binary identity, launch order, timing, payload, outcomes, histograms and
independence of the repeated captures. The individual report shows every
arm's admission and lag checks, including failed launches.

```bash
p=docs/evidence/rx-10v
(cd "$p" && sha256sum -c SHA256SUMS)
python3 -B "$p/test_cadence.py"
python3 -B "$p/results.py" | diff -u "$p/results.md" -
for n in 1 2 ; do
    python3 -B "$p/cadence.py" --report "$p/fixed$n.gz"
    python3 -B "$p/cadence.py" --closed --report "$p/closed$n.gz"
done
```

## Rebuild locally

This used Linux x86-64, rustc 1.100.0 and protoc 35.1 with locked
dependencies cached. Run from a checkout with the pinned RPC files and
these evidence scripts. Use an empty output directory on a host with
CPUs 0–3 available. The optional environment variable accepts only 16
and only on `load-server`. The driver checks the reported setting.

```bash
set -euo pipefail
p=docs/evidence/rx-10v
out=$(mktemp -d)
mkdir "$out/src"
git archive 5b2f3166c91e3dd7dfc3a84182ac2d49013ee584 | tar -x -C "$out/src"
python3 -B "$p/patch.py" | patch --batch --fuzz=0 -p1 -d "$out/src"
export CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0
cargo build -j1 --offline --locked --release --no-default-features \
    --manifest-path "$out/src/rpc-bench/Cargo.toml"
bin="$CARGO_TARGET_DIR/release/rpc-bench"
for pass in fixed1 closed1 closed2 fixed2 ; do
    flags=()
    if [[ $pass == closed* ]] ; then flags=(--closed) ; fi
    python3 -B "$p/cadence.py" --binary "$bin" "${flags[@]}" --output "$out/$pass.gz"
done
```

A rebuild may have a different digest. Keep its raw data separate.
The driver prints the individual report immediately after each capture.
