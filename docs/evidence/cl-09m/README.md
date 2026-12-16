# Does a smaller deadline watcher reduce client CPU?

**Keep the trial out of the runtime.** The
[earlier allocation check](../cl-09l/README.md) saved 2,400 requested
bytes on unary and 208 on server streams with a five-second deadline.
This pilot checks whether that changes CPU per completed RPC and whether
a fresh process running the identical baseline can show a similar change.

CL-09m · December 16, 2026 · [Baseline eaf9495](https://github.com/mingley/pure-protobuf/commit/eaf949585894c93a9e59e15edda4955ecea49b23) · [Trial patch](../cl-09l/watcher.patch)

## Client CPU

The table reports median CPU per call, baseline → trial. Each ratio uses
the median of three within-block ratios. A/A shows the range for an
identical baseline repeat divided by baseline within each block.

| RPC | Deadline | Paced µs/RPC | Trial / base | A/A range | Closed µs/RPC | Trial / base | A/A range |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | None | 37.05 → 32.84 | 0.851× | 0.653–0.888× | 15.12 → 23.06 | 1.042× | 0.986–1.102× |
| Unary | 5 s | 38.10 → 42.06 | 0.995× | 0.878–1.531× | 17.98 → 17.75 | 1.005× | 1.005–1.043× |
| Server stream | None | 34.30 → 39.52 | 0.995× | 1.053–1.344× | 16.55 → 20.63 | 1.047× | 1.094–1.473× |
| Server stream | 5 s | 52.90 → 57.08 | 1.098× | 0.613–0.879× | 18.06 → 31.60 | 1.750× | 1.012–1.842× |
| Client stream | None | 38.23 → 30.92 | 0.892× | 0.804–0.954× | 14.57 → 13.74 | 0.934× | 0.978–1.017× |
| Client stream | 5 s | 35.83 → 49.36 | 1.158× | 1.022–1.260× | 24.21 → 17.74 | 0.790× | 0.995–1.093× |
| Bidi | None | 41.48 → 34.55 | 0.841× | 0.757–0.906× | 16.19 → 15.34 | 1.025× | 1.053–1.716× |
| Bidi | 5 s | 46.71 → 54.51 | 0.973× | 1.040–1.162× | 18.72 → 20.13 | 1.103× | 1.034–1.294× |

With the five-second cap, unary's paired CPU ratio was close to 1 in
both modes. Capped server streams never beat both baselines on CPU
in the same block, with or without pacing. Even runs of the same
executable varied widely. Separate medians can move in the opposite
direction from the median of the three within-block ratios.

## What passed and what remains open?

* All 147,456 measured calls and 9,216 warmups completed with zero
  errors in 144 windows. The cgroup recorded no throttling during those
  windows. We used client CPU 4 and server CPU 3 on an AMD EPYC 9V74.
* **Latency failed the scheduling check.** In all 72 paced windows p99
  dispatch lag exceeded 10% of p50 latency. Of 73,728 scheduled requests,
  1,901 started at least one interval late. On capped unary, the median
  scheduled p99 rose from 217 to 796 µs, with substantial baseline
  variation. The cause remains unresolved.
* In a separate [Massif check](stack.jsonl) the largest observed process
  stack on capped unary was 153,776 bytes in both builds. No trial
  exceeded its baseline across the eight cells. Valgrind 3.24.0 tracked
  stacks only, with zero peak-inaccuracy tolerance, across the entire
  client process including startup. These samples cannot isolate native
  RPC peak stack. The 16 runs verified 128 calls and 32 warmups.

The [benchmark contract](../../benchmark-contract.md) reserves performance
claims for separate hosts. Each window has 1,024 calls, below the 10,000
required for p99. We kept every window in the diagnostic tables and did
not use them for a speed or tail-latency claim.

The [CL-09l tests](../cl-09l/README.md#reproduce) on these same client
sources covered timeout, pre-poll drop and simultaneous cancellation,
expiry and completion. A follow-up needs independent pacing, adequate
sample sizes, randomized order and separate hosts. Preserve those
correctness checks and include TLS, retry, hedging and reconnects.

## How to read the results

Each block ran baseline, the same baseline again (A/A) and the trial in
adjacent windows. We rotated all three through every position. CPU is
client process time per verified RPC, including pacing, message creation
and response checks. The peer runs separately. Its CPU counter includes
warmup and shutdown. A/A and trial ratios divide each cost by the first
baseline label in its block, regardless of execution order. Lower is better.

The [probe](pilot.patch) sends one RPC at a time over a reused plaintext
loopback connection. Each window starts a fresh baseline server and a
fresh client. Both use current-thread Tokio. Each message has a 54-byte
name and each stream carries one request and one reply. The server checks
the timeout is absent or positive within the cap. Echo, completion,
process exit and exact RPC counts must pass. Any failure stops capture
and invalidates the run.

At 4,000/s the client schedules every request 250 µs apart. It sleeps
when early and keeps overdue requests queued. Scheduled p99 includes
dispatch lag and work through the verified reply. Closed windows issue
the next request immediately after completion. They sample CPU without
pacing at each build's own rate. We also save p99 from the call itself.
RSS covers the process and sample buffers after dropping the channel
and waiting 5 ms. One reading cannot establish memory retention.

## Reproduce

Validate the [manifest](manifest.json) and [all windows](rows.jsonl)
offline with Python 3.11+ from the repo root. The report prints both
cost tables including A/A ranges and medians of paired ratios.

```bash
(cd docs/evidence/cl-09m && sha256sum -c saved.sha256)
python3 -B docs/evidence/cl-09m/report.py
python3 -B docs/evidence/cl-09m/test_report.py
```

To repeat on Linux x86-64 with cgroup v2, use the
[CL-09l prerequisites](../cl-09l/README.md#reproduce) plus Valgrind.
Choose two distinct available cores. The builds use the locked sources
offline with one Cargo job, opt-level 2, 16 codegen units and no LTO.
Binary hashes can differ after a rebuild.

```bash
set -euo pipefail
d=docs/evidence/cl-09m
tmp=$(mktemp -d)
out=$tmp/work
bash docs/evidence/cl-09l/probe.sh prepare "$out"
for arm in base candidate; do bash "$d/build.sh" "$out" "$arm"; done
python3 -B "$d/pilot.py" capture "$out" "$tmp/run" --client 4 --server 3
python3 -B "$d/stack.py" "$out" "$tmp/run"
python3 -B "$d/report.py" "$tmp/run"
```
