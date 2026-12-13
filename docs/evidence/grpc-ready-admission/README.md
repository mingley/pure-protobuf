# Can the load generator reject work without an RPC?

**Yes.** Even with immediately ready tasks, 531 of 102,400 offers failed
to get a permit with tracing off. With tracing on, we could inspect
435 of 869 rejections individually. At 385 of those checks, all 32 earlier
permit holders were still waiting for their first poll.

**SB-27l · December 13, 2026 · local diagnostic**
· [Replay the results](#replay-the-results)
· [Repeat on Linux](#repeat-on-linux)
· [Next check for the matrix](#next-check-for-the-matrix)

Keep the current driver and queue limits. Check the generator on isolated
cores before ranking gRPC endpoints or changing how the server produces
replies. These are [ready-task controls](../../../rpc-bench/README.md#is-the-generator-late-before-doing-any-rpc-work).
They involve no network, codec or peer. They cannot establish a speedup
over Tonic or say what caused an earlier RPC rejection.

## Where did the time go?

The [driver](../../../rpc-bench/src/load.rs) schedules the first offer
immediately. For each admitted task, split the delay from its scheduled
arrival to its first poll at the [permit snapshot](../../../rpc-bench/src/load/offers.rs).
The first interval includes driver work and timer delays. The second
includes permit acquisition, task creation and scheduling. The two
intervals add up **for the same task**. Their percentiles need not add up.

The table covers successful tasks with individual timestamps. Each range
spans four run medians. A late task is at least one arrival interval behind
(500 µs at 2,000/s or 125 µs at 8,000/s). The last column counts tasks
that first crossed that threshold between the snapshot and first poll.

| Offers/s | Tasks/run | Observed successes | Due to snapshot, µs | Snapshot to poll, µs | Already late | Became late |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 1,024 | 4,096 | 655–717 | 3.155–3.595 | 2,618 | 12 |
| 2,000 | 4,096 | 16,229 | 681–731 | 3.145–3.775 | 10,503 | 58 |
| 8,000 | 4,096 | 16,104 | 555–588 | 4.537–5.368 | 14,358 | 102 |
| 8,000 | 16,384 | 16,384 | 556–597 | 4.637–5.558 | 14,620 | 97 |

Of 52,813 recorded successes, **42,099** were already late at the
snapshot. Another **269** became late before the first poll. A small
median after the snapshot can hide long waits. At 2,000/s in block 1
with 4,096 tasks the maximum wait from snapshot to first poll was **45.13 ms**.

## What did a rejection look like?

Every recorded rejection showed zero free permits and no worker timestamps.
In **431 of 435** cases the next arrival was already due at the snapshot.
Count earlier admissions whose first poll was strictly later than this
snapshot, regardless of the order in which tasks finished.

| Block | Offers/s | Tasks/run | Rejected | Next arrival already due | Earlier tasks waiting at each rejection |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 2,000 | 4,096 | 105 | 103 | 32 |
| 1 | 8,000 | 4,096 | 280 | 279 | 32 |
| 2 | 2,000 | 4,096 | 50 | 49 | 31 |

A task can finish before it releases its permit. A worker can also
release one between the free-count snapshot and the actual attempt.
Only the attempt decides admission. These records cannot identify the
last permit holder in block 2 or explain why the driver or workers ran
late. The rejection lag sample falls between the snapshot and the next
offer, or the end of the run. [Replay](review.py) checks the resulting
bounds on full-run p50, p99 and maximum lag.

## Did tracing change the results?

One temporary binary ran each setting with tracing on and off, twice in
each order. Each arm offered all 102,400 scheduled tasks. All admitted
tasks succeeded, with zero failures and zero unfinished tasks. Each run
with a rejection exited with status 1 and retained its counters.

| Offers/s | Tasks/run | Nominal window | Plain rejections by block | Traced rejections by block |
| ---: | ---: | ---: | --- | --- |
| 2,000 | 1,024 | 512 ms | 0, 0, 0, 0 | 0, 0, 0, 0 |
| 2,000 | 4,096 | 2,048 ms | 170, 0, 0, 12 | 105, 50, 0, 0 |
| 8,000 | 4,096 | 512 ms | 0, 0, 0, 0 | 280, 0, 0, 0 |
| 8,000 | 16,384 | 2,048 ms | 6, 343, 0, 0 | 14, 137, 283, 0 |

**Coverage matters.** The [temporary patch](ready.patch) kept the first 4,096
offers at most. In the four longest 8,000/s runs, subtracting those
prefixes leaves **48,718 successes and 434 rejections** with no individual
timing. Those 434 account for all rejections in that row with tracing
enabled. In total, 101,531 traced and 101,869 plain tasks succeeded.

Only nine pairs admitted equal work, all with zero rejections. The table
gives median percentage changes from plain to traced within each setting.
The matched runs include three with tracing first and six with tracing
second. CPU was higher with tracing in seven pairs. The two long
schedules each have just **one** match.

| Offers/s | Tasks/run | Matched | CPU | Voluntary switches | Involuntary switches | Lag p50 | Lag p99 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 1,024 | 4/4 | +7.72% | +2.30% | +5.52% | −4.65% | −15.23% |
| 2,000 | 4,096 | 1/4 | +44.94% | +1.03% | +15.63% | +1.18% | +497.26% |
| 8,000 | 4,096 | 3/4 | +64.98% | +1.33% | +30.87% | +2.58% | +7.80% |
| 8,000 | 16,384 | 1/4 | +25.37% | +6.48% | +16.96% | −5.68% | −23.31% |

We pinned the process and both Tokio workers to one shared logical CPU.
The four-CPU cgroup reported no extra throttling. [Whole-process
accounting](../grpc-driver-wakes/README.md#reading-the-counters) includes
startup and JSON output. The scheduling clock stops before serialization.
Switches cannot identify a specific wake or delay. Keep untraced controls
for timing. Host variation and output costs prevent isolating the cost of
recording alone.

## Replay the results

Use Python 3.12 from the repository root. No Rust build or network access
is needed. The first command checks the [archive](cells.json.gz) and
exercises deliberate corruptions. The remaining commands emit CSV for
all runs, individual recorded rejections (zero-based index) and matched
percentage changes. A blank timing field means no observation.

```sh
study=docs/evidence/grpc-ready-admission
python3 -B "$study/test_review.py"
python3 -B "$study/review.py"
python3 -B "$study/review.py" --misses
python3 -B "$study/review.py" --matched
```

## Next check for the matrix

The [extended scenarios](../../../bench/stack-matrix/scenarios/README.md#sb-19-extended-cells)
test whether the workload runs and its counts reconcile. At `18bf31c`,
`generator_cap` considers CPU and rejections. It intentionally leaves
scheduling lag as a diagnostic. Missing lag also becomes zero. The [main matrix](../../../bench/stack-matrix/run.py) checks for
missing lag and applies the [10% rule](../../benchmark-contract.md#41-coordinated-omission-prevention).

**SB-27m** should expose a separate scheduling verdict for extended runs.
Keep validation and overload diagnostics available. Require measured
lag and positive completion p50 before comparing an endpoint. Confirm
CPU headroom and isolation independently.

To reproduce the distinction, pass the 72 earlier [RPC reports](../grpc-driver-wakes/README.md)
through just the extended runner's two functions at the pinned revision.
This holds the CPU flag clear to isolate the lag check. It does not
evaluate the actual hosts or run a scenario. Of the 71 reports over the
lag limit, 42 trigger the rejection check and 29 return no cap. The
remaining report also has rejections.

```sh
original=$(mktemp -d)
git archive 18bf31cb14c94b91d83c90cc35c8b33e7da72abe \
  bench/stack-matrix scripts/rpc-bench-matrix.py | tar -x -C "$original"
python3 -B - "$original" <<'PY'
from collections import Counter
import gzip, json, sys
sys.path.insert(0, sys.argv[1] + "/bench/stack-matrix/scenarios")
import extended_cells as runner
with gzip.open("docs/evidence/grpc-driver-wakes/cells.json.gz") as f:
    cells = json.load(f)["cells"]
steps = [runner.step_from_metrics(c["job"]["rate"], c["metrics"]) for c in cells
         if "control" not in c["job"] and not c["job"].get("gap_ms")]
print(Counter((s["gen_saturated"], runner.generator_cap(s)) for s in steps))
PY
```

## Repeat on Linux

Use Bash, Python 3.12, Rust 1.100.0, protoc 35.1, CPU 1 available to
`taskset` and no preload hooks. The [controller](admission.py) uses the
[existing four-block order](../grpc-driver-wakes/windows.py), 32 permits,
constant arrivals and a 15-second ceiling per run. The first offer is due
at time zero. Each nominal window is the count divided by the rate.

Only the temporary clone reads `PBRS_READY_TRACE`. The public
`load-control` command still rejects `--trace-offers`. The [stall test](stalls.patch)
adds 4 ms immediately before or after the permit check and verifies the
corresponding interval and total. Run it after capture. The same suite
also covers cancellation before first poll and incomplete schedules.

```bash
set -eo pipefail
study="$PWD/docs/evidence/grpc-ready-admission"
work=$(mktemp -d)
echo "$work"
git clone --quiet --shared --no-checkout . "$work/src"
git -C "$work/src" sparse-checkout set --no-cone '/*' '!/docs/evidence/'
git -C "$work/src" checkout --quiet --detach 18bf31cb14c94b91d83c90cc35c8b33e7da72abe
git -C "$work/src" apply "$study/ready.patch"
export CARGO_TARGET_DIR="$work/build" CARGO_INCREMENTAL=0
manifest="$work/src/rpc-bench/Cargo.toml"
cargo build --locked --release --manifest-path "$manifest" --bin rpc-bench
driver="$work/build/release/rpc-bench"
python3 -B "$study/admission.py" "$driver" "$work/cells.json.gz"
python3 -B "$study/review.py" --binary "$driver" --input "$work/cells.json.gz"
git -C "$work/src" apply "$study/stalls.patch"
for arm in traced base
do
  if [ "$arm" = base ]
  then
    git -C "$work/src" apply --reverse "$study/stalls.patch"
    git -C "$work/src" apply --reverse "$study/ready.patch"
  fi
  cargo fmt --manifest-path "$manifest" -- --check
  cargo test --locked --manifest-path "$manifest" --bin rpc-bench --test worker \
    --test fairness --test tonic_fairness --test load_shapes
  cargo clippy --locked --manifest-path "$manifest" --bin rpc-bench --tests -- -D warnings
done
git -C "$work/src" diff --exit-code
```
