# Can an independent producer admit 4,000 requests per second on time?

**Neither scheduling method met the historical lag budget.** The earliest
receiver admission was 17.464 µs after its due time. Even the widest
budget from [CL-09m](../cl-09m/README.md) was 16.6236 µs. The producer
alone missed every prior budget at p99, before the handoff. Keep the
[deadline watcher](../cl-09l/watcher.patch) isolated.

CL-09n · December 16, 2026 · [Source revision](https://github.com/mingley/pure-protobuf/commit/68f5d1dff7089af1420d09d2d75898e9cdf4207a) · [All samples](raw.json.gz)

## How late were the offers?

The [benchmark contract](../../benchmark-contract.md) limits scheduling
lag to 10% of median RPC latency. Applying that rule to the 72 previous
paced windows gives budgets from 10.5714 to 16.6236 µs. The table shows
observed delays and process CPU in µs. Each row covers 10,000 scheduled
offers after 64 warmups. Wake and admission are both relative to the
original due time.

| Block | Method | Wake p50 | Wake p99 | Admission p50 | Admission p99 | ≥ 250 µs late | CPU / offer |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Sleep | 71.45 | 94.67 | 90.72 | 192.89 | 73 | 25.76 |
| 1 | Periodic | 18.63 | 3631.39 | 35.84 | 5094.36 | 209 | 21.82 |
| 1 | Sleep repeat | 67.44 | 772.98 | 86.68 | 1099.68 | 150 | 22.24 |
| 2 | Periodic | 21.95 | 1099.08 | 40.61 | 1280.18 | 235 | 21.80 |
| 2 | Sleep repeat | 67.98 | 3127.06 | 87.38 | 3781.12 | 204 | 23.29 |
| 2 | Sleep | 67.75 | 124.06 | 86.09 | 164.88 | 54 | 22.04 |
| 3 | Sleep repeat | 67.67 | 110.97 | 85.23 | 3392.01 | 187 | 21.19 |
| 3 | Sleep | 67.75 | 129.67 | 85.78 | 2480.30 | 207 | 21.83 |
| 3 | Periodic | 22.24 | 63.16 | 40.21 | 1923.16 | 190 | 20.96 |

All 90,000 measured offers arrived in order. We retained the 1,509 that
arrived at least one interval late. For the two identical sleep runs, the
repeat-to-baseline ratio ranged from 1.37× to 22.93× for admission p99
and 0.863× to 1.057× for process CPU. The run cannot establish a
reliable tail or CPU advantage for either method.

The host exposed an AMD EPYC 9V74 with a four-CPU quota and 50 µs timer
slack. No cgroup throttling was recorded. Core isolation was unverified.
A separate trace-processing task on CPU 4 ended around the start of the
first block. We kept the full run.

**Next check.** Repeat this admission screen on isolated target cores
before building an RPC comparison. Keep counting the producer CPU. If
headroom holds, rerun all four RPC directions with and without the
five-second cap, retaining failures and the cancellation priority tests.
Native peak stack and memory after drain still need measurement.

## What does the probe isolate?

The [Linux probe](admit.rs) schedules one offer every 250 µs against
`CLOCK_MONOTONIC`, independent of completions. Each window uses a fresh
process. Both modes run a producer on CPU 3 and a receiver on CPU 4.
The two sleep windows in each block use the identical binary and arguments.
A seeded randomization rotates all three labels through every position.

* **Sleep** computes the remaining time to each absolute target and calls
  Rust's `thread::sleep`, following the [CL-09m loop](../cl-09m/pilot.patch).
  Here the sleeper runs separately from a receiver that does no RPC work.
* **Periodic** blocks on a Linux `timerfd` with an absolute first expiry and
  a fixed interval. If the read returns several expirations, the producer
  keeps each due offer and assigns the batch a common wake timestamp.
* **Admission** follows a nonblocking send and blocking receive on a
  connected Unix datagram pair. The receiver timestamps each message and
  verifies its sequence. A full queue, missing message or timeout invalidates
  the capture. Neither thread spins. Latency starts at the offer's due time.
* CPU covers both threads from just before starting the producer through
  joining it. We divide by all 10,064 ticks, including warmups. Setup of
  the socket pair and printing happen outside the measurement. Thread
  clocks help attribute the process total. This excludes work that Linux
  charges outside the process.

These results measure the generator and local handoff. There is no RPC,
TLS, Tokio runtime or server. The historical budgets are a feasibility
screen. Actual qualification requires measuring p50 and lag together
in the same [matched-rate RPC windows](../../benchmark-contract.md).

## Reproduce

From the repo root, use Python 3.11+ to check the [saved windows](raw.json.gz)
against the exact [CL-09m rows](../cl-09m/rows.jsonl). The replay checks
the source hash, each window's sample hash, order, counts and timestamps.

```bash
d=docs/evidence/cl-09n
python3 -B "$d/report.py"
python3 -B "$d/test_report.py"
```

To repeat on Linux x86-64 with cgroup v2 and Rust 1.100.0, choose two
available CPU IDs. The harness needs no Cargo build or network peer.

```bash
set -euo pipefail
d=docs/evidence/cl-09n
tmp=$(mktemp -d)
rustc +1.100.0 --edition=2024 -O -D warnings "$d/admit.rs" -o "$tmp/pace"
python3 -B "$d/probe.py" capture "$tmp/pace" "$tmp/run" --sender 3 --receiver 4
python3 -B "$d/report.py" "$tmp/run" --save "$tmp/replay.json.gz"
```
