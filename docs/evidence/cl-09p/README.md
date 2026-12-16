# Can a bounded queue admit 4,000 offers per second on time?

**The generator still missed the budget before handoff.** Submit p99
exceeded 16.6236 µs in all nine windows. A 64-slot queue also rejected
45 offers in one gap between admissions. Keep the deadline watcher
unchanged and repeat on isolated cores before timing RPCs.

CL-09p · December 16, 2026 · [Base 5b2f316](https://github.com/mingley/pure-protobuf/commit/5b2f3166c91e3dd7dfc3a84182ac2d49013ee584) · [Every offer](raw.json.gz) · [Replay](compare.py)

The [start-phase test](phase/README.md) retained another 120,000
offers. All arrived, but submission and admission p99 still missed
in every window. The most frequent late phase moved when the
available clock phases changed.

## Where did the offers go?

The [benchmark contract](../../benchmark-contract.md) limits scheduling
lag to 10% of median RPC latency. The 72 paced [CL-09m windows](../cl-09m/README.md)
give historical limits of 10.5714–16.6236 µs. We used the widest for
this generator diagnostic. Each count below uses the original due time
except handoff, which measures admission minus submit. Columns overlap.

| Handoff | Offered | Rejected | Submit over limit | Handoff alone over limit | Admitted over limit | Admitted ≥250 µs late |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Datagram | 30,000 | 0 | 855 | 23,443 | 23,845 | 633 |
| Datagram repeat | 30,000 | 0 | 1,025 | 24,926 | 25,244 | 922 |
| Queue | 30,000 | 45 | 456 | 17,956 | 18,215 | 560 |

In block 3, **109 submissions fell between two admissions 26.524 ms
apart**. The queue accepted 64 and rejected 45. The datagram repeat
had 151 submissions during a 37.858 ms gap and admitted all of them.
The socket buffer and the queue have different capacities. These
timestamps include receiver scheduling and cannot explain the stalls
or establish the socket's occupancy. Increasing capacity alone would
still leave the sender's lag.

## All windows in execution order

Times are in µs. Process and thread CPU per offer include all 64 warmups
and 10,000 measured attempts, including rejections. We withhold receiver
percentiles for the window with only 9,955 admissions. Repeating the
same datagram binary produced admission p99 ratios of 0.96–17.86×
within blocks. The variation rules out a reliable speed comparison.

| Block | Handoff | Submit p99 | Handoff p99 | Admission p50 | Admission p99 | Process CPU | Sender CPU | Receiver CPU |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Datagram | 62.71 | 147.29 | 21.05 | 518.52 | 88.45 | 84.81 | 3.52 |
| 1 | Queue | 52.30 | 997.52 | 17.72 | 1,362.65 | 81.16 | 78.44 | 2.71 |
| 1 | Datagram repeat | 227.58 | 714.22 | 20.59 | 1,468.45 | 86.00 | 82.37 | 3.52 |
| 2 | Queue | 66.41 | 214.85 | 17.61 | 737.73 | 85.07 | 82.33 | 2.70 |
| 2 | Datagram repeat | 84.34 | 5,561.15 | 21.18 | 5,813.73 | 98.80 | 88.18 | 10.61 |
| 2 | Datagram | 38.36 | 6,054.57 | 18.10 | 6,054.60 | 85.21 | 81.97 | 3.22 |
| 3 | Datagram repeat | 44.34 | 12,743.85 | 19.93 | 12,743.89 | 84.62 | 81.47 | 3.15 |
| 3 | Datagram | 364.47 | 67.98 | 18.33 | 713.72 | 88.66 | 85.83 | 2.83 |
| 3 | Queue | 32.82 | — | — | — | 84.82 | 82.72 | 2.10 |

* Each window ran in a fresh process. The [CL-09o control](../cl-09o/admit.rs)
  and its repeat used identical arguments. The seeded rotation put each
  label in every position once. All arms used an absolute periodic
  `timerfd` 80 µs early, then waited until due. Every expiration retained
  its original 250 µs schedule, including batched timer reads.
* The [queue patch](queue.patch) sends the same eight-byte sequence
  with `sync_channel(64)` and nonblocking `try_send`. Both receivers
  block and record admission immediately on return. The sender records
  submit just before each attempt. The three raw columns give nanoseconds
  from timer expiry to read, due to submit and due to admission. A queue
  rejection leaves `-1` for admission. Each missing ID must match a full
  queue at the sender. Datagram send errors, mismatches and timeouts
  invalidate capture. All 576 warmups arrived.
* On this shared Linux AMD EPYC 9V74 VM, both threads checked affinity
  before and after. Sender CPU 0 and receiver CPU 4 had distinct sibling
  sets. Neither was isolated. The cgroup allowed CPUs 0–4 with a four-CPU
  quota and recorded zero throttle events during the windows.

**Next check.** Repeat on isolated cores. If the generator has headroom,
repeat all four RPC directions with and without a five-second deadline.
Measure lag against each matching RPC p50, include rejected and failed
calls, and check timeout, cancellation, CPU, native stack and retained
bytes after drain. No RPCs or Tonic comparisons ran here.

## Did the timer return too late?

A [replay](submit.py) at `3e860a7` found that timer-read p99 alone
exceeded 16.6236 µs in five of the nine windows. All nine missed at
submission. The [sender](../cl-09o/admit.rs) reads a timer set 80 µs
early and waits until each due time. One read can cover several offers.

Of **2,336 late submissions**, 544 were already past the limit when the
sender submitted the previous offer. The timer read was over the limit
for 390 more. In three others, the later of these timestamps fell
between due and the limit. For the remaining **1,399**, both timestamps
were at or before due. The replay uses the previous submission even
across the warmup boundary and retains rejected attempts.

Two datagram windows exceeded 100 misses per 10,000 on this last
group alone. Many fell in the second position of each four-offer
millisecond. Each position had 1,250 scheduled offers per half. The
table counts misses in that position over misses in all four positions
when both timestamps were by due.

| Datagram window | First half | Second half | Total |
| --- | ---: | ---: | ---: |
| Block 2 repeat | 153/165 | 440/450 | 593/615 |
| Block 3 baseline | 181/208 | 153/188 | 334/396 |

The pattern is exploratory. Each window has its own start time.
These timestamps cannot distinguish a scheduling pause from work in
the sender. On isolated cores, vary the start offset within a millisecond
and record the absolute timer phase before changing the guard.

```bash
python3 -B docs/evidence/cl-09p/submit.py
python3 -B docs/evidence/cl-09p/test_submit.py
```

## Replay and repeat

From the repository root with Python 3.11 or newer, replay offline.

```bash
d=docs/evidence/cl-09p
python3 -B "$d/compare.py"
python3 -B "$d/test_compare.py"
```

For a new diagnostic on Linux x86-64 with cgroup v2, select two
available CPUs on different cores. The replay hashes the patch with
standard unified diff context markers and checks the generated Rust
source digest at capture. The original control stays unchanged.

```bash
set -euo pipefail
d=docs/evidence/cl-09p
tmp=$(mktemp -d)
src=docs/evidence/cl-09o/admit.rs
rustc +1.100.0 --edition=2024 -O -D warnings "$src" -o "$tmp/base"
patch --fuzz=0 -o "$tmp/queue.rs" "$src" < "$d/queue.patch"
rustc +1.100.0 --edition=2024 -O -D warnings "$tmp/queue.rs" -o "$tmp/queue"
python3 -B "$d/compare.py" "$tmp/raw.json.gz" --capture "$tmp" --sender 0 --receiver 4
```
