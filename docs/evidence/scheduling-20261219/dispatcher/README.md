# Pinning scheduled arrivals to one of two client CPUs

[All cases](cases.md) · [162 client runs](runs.csv) · [Metrics](reports.jsonl.gz) · [Clock control](clock.csv) · [Previous dispatcher](../pacing/)

**No scheduled latency comparison qualifies.** Of 108 RPC runs,
62 completed every call. Three also kept peak lag within 10% of median
completion latency. In all three, the matching ready tasks exceeded
that time limit. The table shows those exceptions in ms, with block
numbers from the raw data.

| Block | Client | Offers/s | Limit | RPC peak | Ready peak |
| ---: | --- | ---: | ---: | ---: | ---: |
| 0 | Tonic | 6,500 | 1.072 | 0.741 | 46.121 |
| 2 | Native | 6,500 | 1.071 | 0.754 | 24.644 |
| 5 | Tonic | 17,000 | 1.073 | 0.693 | 21.742 |

At 6,500/s, pinning reduced median native dispatch lag from 696.5 to
1.3 µs. It increased client CPU per two-second run from 477 to 2,411 ms.
For Tonic the same change cut median lag from 678.0 to 1.8 µs and
increased CPU from 568 to 2,519 ms.

All 5,238,054 intended offers reached admission across the 162 runs.
There were no failures or unfinished calls after admission. Pinning
eliminated 379 ready-task rejections against the default. For native
RPCs, rejections rose from 44,920 to 49,035 per 582,006 offers. For
Tonic they fell from 57,761 to 52,768. One worker without pinning
rejected fewer offers than either alternative for both RPC clients.
The spinning driver remains disabled. Repeat on independent, idle
hosts with the same controls before comparing latency.

## Test design

[TailBench](https://doi.org/10.1109/IISWC.2016.7581261) models arrivals
independently of previous completions. The experiment keeps the benchmark's
original absolute due times, even after a stall. [Shinjuku](https://www.usenix.org/conference/nsdi19/presentation/kaffes)
uses a dispatcher core and measures latency from a separate unloaded client
machine. Here the two endpoints share one host with a four-CPU quota.
Affinity constrains placement. It cannot reserve a physical CPU or eliminate
preemption. Both binaries use Rust 1.100.0 with ThinLTO and one codegen
unit. The [lockfile](../../../../rpc-bench/Cargo.lock) pins Tokio 1.53.1,
Tonic 0.14.6, h2 0.4.19 and Prost 0.14.4.

- [Baseline](https://github.com/mingley/pure-protobuf/commit/6d02173e8429da98837f8d8410b2c161e6b2b9ea)
  runs the default two Tokio workers or one worker on two logical CPUs.
- The [disabled patch](trial.patch) starts one worker on the first CPU.
  After verifying placement it pins the main thread to the second, yields
  once per offer, then spins until the deadline. That thread tries admission
  and polls the call once. A pending call transfers to the worker for an
  unconditional poll, even if a wake raced the handoff. The driver keeps
  the same timeout, outstanding-call cap and limit on late offers.
- Each client runs against the unchanged two-worker Tonic server with
  Prost, one connection, zero request bytes and two 64-byte replies
  separated by 10 ms. Each measurement follows three warm-up calls.
  The matching ready-task control runs without a server, socket or RPC.
- Six blocks cover all six client orders. The schedule shuffles cases
  within each block and swaps the CPU pairs 0–1 and 2–3 between blocks.
  One lock serializes runs. Each two-second window allows 512 calls
  in flight. Starting at zero and rounding each period to whole ns gives
  13,001, 34,000 and 50,000 scheduled offers.
- A run must complete every intended call without a rejection, failure
  or missing offer. Peak lag at first poll must be at most 10% of median
  end-to-end latency. The second screen applies that same time limit to
  the complete ready-task control for the same block, rate and driver.
  This diagnoses generator headroom. A first poll does not establish
  when bytes reached the socket.

The [checker](report.py) reconciles planned, offered, dispatched, rejected,
completed, failed and unfinished counts. A missing offer is one that did
not reach admission. Rejections reached admission and found no permit.
The CSV includes CPU time in ms, latency and scheduling times in ns,
involuntary context switches, cgroup throttle events and the number of
pinned offers at least one period late before admission. The archive
omits histogram bins and individual latency samples.

## Idle clock control

[One thread](clock.rs) polls the monotonic clock until each deadline
with no other work in its loop. Six independent runs per rate alternate
the same two dispatcher CPUs. They provide context for the observed
maxima. They cannot identify the cause of any particular RPC stall.

Peak delay exceeded 1 ms in 15 of 18 runs and 10 ms in 11 runs.
The cgroup reported no throttling events during these controls.

| Offers/s | Minimum peak ms | Median peak ms | Worst peak ms | Runs over 10 ms |
| ---: | ---: | ---: | ---: | ---: |
| 6,500 | 0.292 | 18.711 | 32.187 | 4/6 |
| 17,000 | 0.754 | 10.738 | 26.264 | 3/6 |
| 25,000 | 0.952 | 20.041 | 33.425 | 4/6 |

## Verification and replay

All 118 [release tests](tests.log.gz) passed. They include a wake during
the first poll, timeout, cancellation, stalled permit and delayed offer.
Preflight also rejected ambiguous initial affinity, identical worker and
dispatcher CPUs, an unavailable CPU and a second worker.

Run from the repository root on Linux with four available logical CPUs.
Use Python 3.10 or newer, `taskset`, `flock` and a readable cgroup v2
`cpu.stat`. [Binary hashes](builds.json) identify the exact captured pair.

```sh
d=docs/evidence/scheduling-20261219/dispatcher
bash "$d/replay.sh"
out=$(mktemp -d)
python3 -B "$d/report.py" "$d/reports.jsonl.gz" "$out" > "$out/cases.md"
cmp "$d/cases.md" "$out/cases.md"
cmp "$d/runs.csv" "$out/runs.csv"
```
