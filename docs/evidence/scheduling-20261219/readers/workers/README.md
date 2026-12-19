# Eight uploads against one Tonic server build

Shared Linux x86-64 host · AMD EPYC 9V74 · Rust 1.100.0 · dev-loop

[All cases](cases.md) · [Samples](samples.csv) · [Builds](binaries.sha256) · [Original comparison](../uploads.md)

The previous longer run lost 5.8% with Prost and 6.4% with generated
pbrs when changing just the client. This repeat asks whether the losses
survive a change in client worker count and how much variation we see
when we make no change at all.

Changing the client from two workers to one raised the rate for
**every build** in the paired medians. That includes the Tonic client.
Splitting by CPU placement reveals one exception. With generated
pbrs the repeat ran at 0.962× on CPUs 2 and 3 and 1.260× on CPUs
0 and 1. For 9561e101 with Prost, client CPU fell from 35.02 to 15.11 µs/call
and voluntary switches from 1.152 to 0.194 per call. Tonic server CPU
rose from 27.01 to 30.14 µs/call. End-to-end p99 fell from 442.9 to
369.4 µs. Generated pbrs showed the same direction on all four measures.

The older losses did not repeat consistently. At two workers the
current client won 8/16 blocks with Prost and 9/16 with pbrs against
eb064ec5. Its identical repeat won 8/16 and 11/16. With one worker
the first run won 7/16 with each codec. These results do not establish
a revision effect. The cgroup recorded no throttling in these runs.

| Native codec | Workers | Current / previous | Repeat / previous | Median absolute difference between identical builds |
| --- | ---: | ---: | ---: | ---: |
| Prost | 1 | 0.996× | 0.987× | 9.0% |
| Prost | 2 | 0.998× | 0.986× | 17.1% |
| pbrs | 1 | 0.993× | 1.008× | 5.7% |
| pbrs | 2 | 1.015× | 1.104× | 11.1% |

The final column is the median of `abs(current / repeat - 1)` over 16
pairs. It describes typical variation within a block. It does not estimate
uncertainty in the paired median. A useful next comparison would pin the driver and
callers independently while keeping two runtime workers for each client.

## Design

The server always uses Tonic 0.14.6 and Prost 0.14.4 from 9561e101.
Each trial starts fresh server and client processes on disjoint CPU
pairs. Both endpoints use plaintext loopback on one connection. The
server has two Tokio workers. The client runs either one or two workers
on the same pair of CPUs. This changes the runtime pool size, leaving
room for the main thread, the operating system and other host work.
Each of 65,536 calls uploads eight 1 KiB payloads. Eight calls run at
once. Process CPU and context switches include startup and 64 warmups.

The four clients are eb064ec5, 9561e101, a second invocation of the
same 9561e101 binary and Tonic from 9561e101. Tonic always uses Prost.
Each native codec gets 16 complete blocks of eight runs. For each CPU
placement the [Williams design](https://doi.org/10.1071/CH9490149)
puts each arm in each position once and immediately after every other
arm once. Ratios use paired blocks. We keep both identical-binary
comparisons separate. All results here are diagnostics. The main
endpoint matrix still requires equal worker counts.

[Caladan](https://www.usenix.org/conference/osdi20/presentation/fried)
shows how quickly interference can change service times. Here, swapping
the CPU pairs and repeating one binary helps expose variation on a
shared host. It cannot reproduce physical CPU isolation. The OS
switch counters do not identify Rust tasks or particular wakeups.
[Tokio's scheduler](https://tokio.rs/blog/2019-10-scheduler) can move
ready tasks between workers even when there are few OS context switches.

## Replay

The host had four CPUs of quota. The [parent replay](../replay.sh) builds the same pair of clients and
prints its output directory. Use that directory for `run`. The driver
checks the worker settings and both commands in each endpoint report.
The reporter can recheck those reports while the run directory exists.

```bash
d=docs/evidence/scheduling-20261219/readers/workers
python3 -B "$d/report.py" "$d/samples.csv" | diff -u "$d/cases.md" -
export PBRS_BENCH_LOCK=/tmp/pbrs-bench.lock
python3 -B "$d/run.py" "$run/before" "$run/candidate" "$run/workers" --cpus 0,1 2,3
python3 -B "$d/report.py" "$run/workers/samples.csv" --check-runs
```
