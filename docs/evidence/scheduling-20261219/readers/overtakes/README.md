# Waiting for an HTTP/2 stream

[Per-case counts](cases.md) · [Summaries by run](summary.jsonl.gz) · [Opt-in patch](probe.patch) · [Replay](replay.sh)

One fixed Tonic server, one connection, 256 peer slots. The four
closed-loop cases match the [unmodified workload](../../admission-queue/indexed/RESULTS.md#workload).
The probe applies to eb064ec5. It adds an event counter and timestamps
to the native client only. Its release binary and all probe runs are
separate from throughput comparisons.

Across all 24 processes, 1,340,990 attempts matched as many IDs and
first replies. None retried or went unfinished. No call blocked at 128
callers. At 1,024 callers, 220,835 of the 225,935 blocked attempts
were overtaken. In the median block, 98.97% of first-reply time in
the slowest 1% elapsed between the initial capacity check and ID
commitment. The largest observed inversion involved 9,320 later checks.

An attempt is blocked if its first capacity check under the stream lock
fails. It is overtaken if another attempt on the same connection checks
later but commits an ID first. The younger ID count includes all such checks,
including attempts that began earlier but took longer to reach the lock.
Only committed blocked attempts enter those percentiles. The reporter
also counts later starts, arrivals after blocking, repeated polls,
registration changes, retries and attempts that never acquired an ID.
Repolls can include optimistic polls with a no-op waker.

The tail consists of single-attempt calls at or above each run's
first-response p99. Tail check to ID divides the sum of time from first
check to commitment by the sum of scheduled-to-first-reply time for
these same calls. This includes waiting for slots that other calls
legitimately hold. It cannot isolate the cost of overtaking. The time
before the first check and after ID commitment is accounted for
separately. Each row also records its own p50 overtaking count in this tail.

## Why try an ordered queue

[Shenango](https://www.usenix.org/conference/nsdi19/presentation/ousterhout)
uses time in queues as a signal of contention. Here, occupancy alone
cannot distinguish one orderly wait from many lost races.
[Shinjuku](https://www.usenix.org/conference/nsdi19/presentation/kaffes)
motivates a second constraint. An idle or canceled waiter should never
hold a usable slot indefinitely.

A rough scale check uses a random choice at each slot release. With
`B` blocked callers, the chance of still waiting after `k` independent
choices is `(1 - 1/B)^k`. At 1,024 callers and 20,768 completions/s
in the [earlier run](../../admission-queue/indexed/RESULTS.md), that
gives about 170 ms for p99 with `B = 768`. The measured 175 ms includes
the first reply. This is a hypothesis about scale. Releases are bursty
and choices depend on the executor. The single-server arrival and
service assumptions of [Boxma et al.](https://arxiv.org/abs/1207.4449)
do not describe this closed population of streams.

The [ordered queue experiment](../ordered/) tests notifying older waiters
first, with a fallback on the next driver poll if capacity remains.
It measures tail time, CPU and throughput on uninstrumented builds.
[Increasing the fallback delay](../probes/) still allowed one waiting
caller to lose 32 consecutive chances to open a stream.

## Reproduce

From the repository root, run `bash docs/evidence/scheduling-20261219/readers/overtakes/replay.sh`.
The [reporter](admission_trace.py) checks one monotonic event sequence,
increasing odd IDs, a completion footer and matching first-response
counts and quantiles from the same process. A 300,000-row cap rejects
overflow. A Fenwick tree counts earlier commits with later checks.
The oracle covers 576 randomized orderings plus retries, censoring,
truncation and load-report checks. Replay keeps compressed event CSVs
locally. The archive keeps their uncompressed SHA-256 digests, counts,
quantiles and matched timing sums. To recheck each event, use
`python3 -B summary.py /path/to/records` from this directory.
