# Which part of the offer misses the deadline?

**An 80 µs early wake brought median submit lag down to 0.02 µs.
Admission still missed the widest historical budget in 28,463 of
30,000 guarded offers.** Most crossed the limit between the sender
preparing a datagram and the receiver returning from the read. Even
before that handoff, submit p99 missed the budget in all nine windows.

CL-09o · December 16, 2026 · [Revision](https://github.com/mingley/pure-protobuf/commit/48b547a870329456ea03ed4de6dc6f72e0dbae05) · [Every offer](raw.json.gz) · [Prior study](../cl-09n/README.md)

## Results at 4,000 offers per second

All times are in µs. CPU is process time per offer, including warmups.
The [benchmark contract](../../benchmark-contract.md) limits scheduling lag
to 10% of RPC p50. The 72 paced [CL-09m windows](../cl-09m/README.md)
give historical limits of 10.5714–16.6236 µs. This screen measures
generator headroom alone. Qualification still requires RPCs with p50
and lag measured together.

| Block | Mode | Submit p50 | Submit p99 | Admission p50 | Admission p99 | CPU |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Periodic | 25.77 | 106.22 | 49.45 | 291.88 | 30.14 |
| 1 | Guard | 0.02 | 74.80 | 21.09 | 3,133.58 | 86.02 |
| 1 | Periodic repeat | 25.09 | 102.85 | 47.89 | 422.37 | 25.82 |
| 2 | Guard | 0.02 | 31.48 | 24.97 | 79.49 | 87.07 |
| 2 | Periodic repeat | 24.41 | 96.97 | 45.41 | 225.05 | 24.55 |
| 2 | Periodic | 25.75 | 62.33 | 49.19 | 111.61 | 24.73 |
| 3 | Periodic repeat | 25.38 | 81.60 | 51.87 | 234.14 | 25.87 |
| 3 | Periodic | 23.84 | 82.35 | 49.02 | 123.01 | 24.43 |
| 3 | Guard | 0.02 | 1,884.00 | 23.21 | 2,131.00 | 78.87 |

The guard cost 3.23× the periodic baseline's process CPU per offer
(median paired ratio). Identical periodic repeats varied by 1.45–2.02×
in admission p99. All 90,000 measured offers arrived in sequence.
We kept the 1,168 admissions at least one 250 µs interval late.

### Where did guarded offers first exceed 16.6236 µs?

| First timestamp beyond the limit | Offers |
| --- | ---: |
| Timer read returned | 497 |
| Immediately before send | 257 |
| Immediately after receive | 27,709 |
| Total | 28,463 |

The [replay](report.py) classifies each offer against its original due
time. Separately, **the handoff alone exceeded the limit on 28,264
guarded offers**, including some already late when sent. It includes
sender work, Unix socket operations, queueing and receiver scheduling.
These timestamps cannot identify which part dominated.

## How to interpret the test

* A fresh [Linux process](admit.rs) runs each window. Both periodic
  windows use the same binary and arguments. A seeded order puts each
  label in each position once. Every window has 64 warmup and 10,000
  measured offers, with independent absolute due times 250 µs apart.
* Periodic uses a Linux `timerfd` set to the first due time. Guard sets
  the same timer 80 µs earlier, then spins until the original due time
  if needed. Neither mode sends early. A read covering several
  expirations preserves each original due time and a shared read time.
* The sender records submit just before the nonblocking Unix datagram
  send. The receiver records admission after a blocking receive.
  Sequence mismatches, queue errors, timeout or affinity mismatch
  invalidate the window. Process CPU includes both threads and joining
  the sender. The raw rows store nanoseconds from expiry to timer read,
  then from due to submit and admission. For Guard, subtract 80,000 ns
  from the first value to get timer read relative to due.
* On this AMD EPYC 9V74 Linux VM, each thread verified its own
  affinity before and after the loop. CPUs 0 and 4 had distinct
  single-CPU sibling sets. Linux reported CPUs 0–4 available, a
  four-CPU quota, 50 µs timer slack, a real-time priority limit of
  zero, and no isolated CPUs. Other work ran on the host. We observed
  zero cgroup throttle events. Host isolation remains unverified.

**Next check.** Test a shared-memory handoff on isolated cores against
the periodic repeat, preserving every scheduled offer and both threads'
CPU costs. Keep the deadline watcher unchanged. The failed generator
control rules out a qualified RPC timing run here. All four RPC
directions, timeout and cancellation behavior, stack and memory after
drain remain open.

## Replay or repeat

From the repository root, replay with Python 3.11 or newer.

```bash
d=docs/evidence/cl-09o
python3 -B "$d/report.py"
python3 -B "$d/test_report.py"
```

For a new capture, select two available CPUs on different cores on
Linux x86-64 with cgroup v2 and Rust 1.100.0. The probe needs no Cargo
build or network connection.

```bash
set -euo pipefail
d=docs/evidence/cl-09o
tmp=$(mktemp -d)
rustc +1.100.0 --edition=2024 -O -D warnings "$d/admit.rs" -o "$tmp/pace"
python3 -B "$d/probe.py" capture "$tmp/pace" "$tmp/run" --sender 0 --receiver 4
python3 -B "$d/report.py" "$tmp/run" --save "$tmp/replay.json.gz"
```
