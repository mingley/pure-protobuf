# HTTP/2 admission at the stream limit

[Before](https://github.com/mingley/pure-protobuf/commit/48abf11b7ea735897aafdcc0e627f1ac67910aba) · [Indexed](https://github.com/mingley/pure-protobuf/commit/9e188dc06ea1bbdaa3424bae50689e689ef2d550) · [All client runs](peer/cases.md) · [Raw load reports](peer/reports.jsonl.gz)

On a full connection the old client searched a list for canceled
registrations before each insertion. Filling N slots took quadratic
work. The [indexed queue](../../../../../pbrs-grpc/src/h2_backend/proto/streams/counts.rs)
uses a slab with one cancellation token per blocked request. It allocates
the registry only on first use. Insertion is amortized constant time.
Cancellation removes the slot immediately and releases the task outside
the registry lock. The registry retains capacity up to the historical
peak. This bounds storage by peak concurrent waiters, with no fixed
per-connection cap on callers.

Each capacity change drains the current round. Work scales with its
peak occupancy, including holes. A stale token cannot cancel a newer
occupant of the same slot. Even at round counter exhaustion the client
retires the registry and frees its slab. The driver still notifies all
live waiters. Reuse of canceled slots can change notification order.
There is no FIFO guarantee. Charging a stream to an unpolled waiter
could strand other callers.

## Registration cost

Linux x86-64, AMD EPYC 9V74, shared host, Rust 1.100.0. A single thread
on CPU 3. Ten paired blocks alternate arm order and shuffle cases.
Elapsed ns per waiter include callback delivery. Ratios above one favor
the indexed build. Wins count faster paired blocks.

| Work | Waiters | Before ns | Indexed ns | Ratio | Wins | Fat LTO ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 1 | 63.0 | 50.7 | 1.220× | 9/10 | 1.179× |
| Burst | 1,024 | 303.3 | 37.2 | 8.505× | 10/10 | 8.418× |
| Repoll | 1,024 | 36.2 | 9.8 | 3.695× | 10/10 | 3.523× |
| Replace | 1,024 | 34.6 | 25.9 | 1.345× | 10/10 | 1.427× |
| Cancel | 1 | 27.6 | 27.5 | 0.996× | 4/10 | 1.000× |
| Cancel | 8 | 26.6 | 27.4 | 0.988× | 3/10 | 0.994× |
| Cancel | 1,024 | 650.1 | 29.1 | 21.957× | 10/10 | 22.072× |

[With stream locks](guarded/release/cases.md) · [Samples](guarded/release/samples.csv) · [Fat LTO](guarded/lto/cases.md) · [Samples](guarded/lto/samples.csv)

The [lock model](guarded.rs) takes both production mutexes for a blocked
poll on the original build. Indexed admission skips the send-buffer lock
while blocked and retakes the engine lock after cloning. Both lock the
engine for a drain. Small cancellations were close or slower. At two
waiters the ratio went from 1.014× to 0.996× with LTO. The model omits
networking, contention, scheduling, header conversion and stream-ID checks.

[Queue only](release/cases.md) · [Samples](release/samples.csv) · [Fat LTO](lto/cases.md) · [Samples](lto/samples.csv)

Without either outer lock all 28 medians improved in both builds. At
1,024 waiters a burst improved 12.882× and 11.028× respectively. This
isolates the registry. The [driver](driver.rs) fills and drains every
burst, then drops all tokens. Repoll retains the same task, replace
alternates task owners, and cancel drops and reinserts one at a time.
These three start with a full queue and drain after timing. Each run
checks every task's wake count. The [runner](run.py) extracts production
registration, drain and notification functions. It pins atomic-waker
1.1.2 and slab 0.4.12. Raw files label the indexed arm `reuse`.

## Space and allocation costs

[Allocation counts](allocations.csv) come from a separate binary with
the repository's [counting allocator](../../../../../bench/devloop/compression/src/allocator.rs).
The token field grew from 8 to 24 bytes on x86-64. The measurement
excludes the preallocated array of tokens and uses a no-op waker. Bytes
count allocation requests including each new size on growth. They do
not measure live memory or RSS.

| Phase | Waiters | Calls before → indexed | Bytes before → indexed |
| --- | ---: | ---: | ---: |
| Cold fill | 1 | 2 → 2 | 72 → 136 |
| Warm fill | 1 | 1 → 0 | 40 → 0 |
| Cold fill | 1,024 | 1,033 → 10 | 57,312 → 32,776 |
| Refill after cancellation | 1,024 | 1,024 → 0 | 40,960 → 0 |
| Warm fill | 1,024 | 1,024 → 0 | 40,960 → 0 |
| Drain | 1,024 | 9 → 9 | 49,056 → 49,056 |

## Where the CPU went

[Collapsed profiles](profiles/) from the release queue harness show why
the first insertion strategy matters. In the 1,024-waiter burst the
inlined registration loop accounted for 293/344 leaf samples before
and 91/340 after indexing. In the cancellation loop it accounted for
612/657 and 97/253. Dropping indexed tokens accounted for 106/340 and
78/253. These are sampling shares in different binaries. Inlining can
group several operations at one symbol.

Use a separate run under gperftools with `CPUPROFILE_FREQUENCY=500`,
`TCMALLOC_STACKTRACE_METHOD=libgcc` and `LD_PRELOAD` pointing to
`libprofiler.so`. Set `CPUPROFILE` to a fresh output path for each
invocation. On CPU 3 run `admission burst 1024 4001` and
`admission cancel 1024 4001` on the original build. Use 50,001 rounds
for indexed. Export with `pprof --collapsed`. Timed runs exclude the
profiler.

[Correctness and resource checks](CHECKS.md) · [Practical effect on the client](RESULTS.md)

## Experiments

The first two versions detached the registry on each drain.
[Per-round allocation](pilots/one/cases.md) and [storage
recycling](pilots/two/cases.md) lost on a one-waiter burst, at 0.809×
and 0.720×. [Keeping the registry](pilots/three/cases.md) reached
1.150×, but cloning arbitrary wakers under a mutex can deadlock.
All three patches are disabled.

[54f2b2fa](https://github.com/mingley/pure-protobuf/commit/54f2b2fa76a80d67f60b08d18d11393de352acf7)
clones outside the locks, rechecks capacity and queues a displaced
waker for later release. Replacement slowed at all seven widths in
[release](batch/release/cases.md) and [fat LTO](batch/lto/cases.md).
[9e188dc0](https://github.com/mingley/pure-protobuf/commit/9e188dc06ea1bbdaa3424bae50689e689ef2d550)
returns that one task directly to the caller, who releases it after
unlocking. No other task needs deferred delivery on this branch.

## Replay

Run from a checkout containing both revisions. Use Linux, Python 3.11+
and Rust 1.100. Each build uses a temporary directory. `guarded` and
`queue` build default release and fat LTO with one code generation unit
in the LTO arm. `load` builds the repository's thin LTO RPC profile.

```bash
d=docs/evidence/scheduling-20261219/admission-queue/indexed
CORE=3 bash "$d/replay.sh" guarded
CORE=3 bash "$d/replay.sh" queue
SERVER_CPUS=0,1 CLIENT_CPUS=2,3 bash "$d/replay.sh" load
python3 -B "$d/verify.py"
```

Use `trace` for the first rejection study. Use `one`, `two`, `three`,
`batch` or `load-batch` instead for earlier
variants. The three patches apply in an isolated Git index. All six
release driver builds reproduced their recorded SHA-256 digests on this
host. CPU frequency, contention and executable layout can still vary.
