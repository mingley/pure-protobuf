# Reproduce the admission trace

This uses the [RX-10s workload and stock release build](../rx-10s/BUILD.md)
at [525860a](https://github.com/mingley/pure-protobuf/commit/525860a3da24bd3d6e6dfd247827aec976c593e3).
The native client and both servers share the same executable. The
[driver](admission.py) reuses the timing schedule and launcher and
adds only `--trace-offers=640` or `--trace-offers=64` to the client.
The server runs normally. Neither process has a socket observer.

## Capture

From the repository root use Linux x86-64, Python 3.11+, `taskset` and
a quiet host with CPUs 0–3 available. Follow the RX-10s build instructions
through the stock executable. The socket probe is unnecessary. Set
`out` to a fresh directory containing that executable as `stock`.

```bash
set -euo pipefail
d=docs/evidence/rx-10t
taskset -c 0-3 python3 -B docs/evidence/rx-10s/fixed.py "$out/stock" --rebuild \
    --output "$out/timing.gz"
taskset -c 0-3 python3 -B "$d/admission.py" "$out/stock" --rebuild \
    --output "$out/offers.gz"
python3 -B "$d/diagnose.py" "$out/offers.gz" --stock "$out/stock" --timing "$out/timing.gz"
```

For this packet we reused the original [uninstrumented control](../rx-10s/timing.gz).
The saved trace ran later. For an exact executable match omit `--rebuild`.
On local rebuilds the launcher records the new SHA-256 and checks it
again after capture. The replay checks the same digest in both files.

## Read the events

Every launch uses one connection with eight permits and a native Prost
client on CPUs 0–1. The server uses CPUs 2–3. Each process has two Tokio
workers. Each admitted call returns four 1 KiB replies. The client verifies
the bodies and terminal status. Each combination of one or eight response
slots and burst or 10 ms gaps runs all six permutations of native baseline,
identical repeat and Tonic. The client offers 640 calls at 500/s for a
burst and 64 calls at 50/s for spaced replies.

The [admission recorder](../../../rpc-bench/src/load/offers.rs) captures
a timestamp just before reading the number of free permits and attempting
to acquire one. **Scheduled to offer** includes late wakeup and loop work.
The timer wake itself has no timestamp. **Offer to task start** includes
the admission check, spawning and waiting for the first task poll.
**Active time** runs from that poll to client completion. It includes
service and scheduling on both endpoints. Permit release follows completion
accounting. A task can release its permit between the free-count snapshot
and a successful acquisition.

A rejection records neither task start nor finish. Replay determines
which earlier tasks had yet to start and which had started without a
recorded finish at the pre-check timestamp. The rejection decision lies
between that timestamp and the earlier of the next offer or the current
due time plus the maximum scheduling lag. For the last offer, elapsed
launch time replaces the next offer. The [rejection branch](../../../rpc-bench/src/load.rs)
records lag immediately after the failed acquisition.

A task starting after this upper bound was still pending at rejection.
A task already started before the lower bound and finishing after the
upper bound was active throughout. Remaining slots are unresolved.
Repeated rejections may count the same task several times.

The [replay](diagnose.py) validates timestamps, schedules, outcomes,
permit counts and aggregate quantiles against every recorded event.
It reports pooled diagnostic p99 for scheduled-to-offer across all
offers and the two later stages across admitted calls. The latter two
exclude rejections, which never reached those stages. Performance gates
keep the full offered denominator. The uninstrumented and traced runs
must each complete all offers, meet the RX-10s maximum lag and
achieved-rate limits and show zero quota throttling. The replay
withholds CPU and latency summaries for any arm with a rejected call.
