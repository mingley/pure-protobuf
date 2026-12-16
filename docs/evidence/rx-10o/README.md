# Where do slow first replies wait?

**A delayed handler explains only part of the eight-slot tail.** The
native server deferred 488 of 12,288 traced handlers (4%). Among the
slowest first replies in each launch, 32 of 126 (25%) hit that path.
At one slot, none of the 12,288 did. A change to handler scheduling alone
would leave most slow calls untouched.

[Source · `525860a`](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3) ·
[Results by launch and slow call](compact.jsonl.gz) ·
[Previous scheduling trial](../rx-10n/README.md) ·
[Endpoint benchmarks](../../benchmarks/README.md#grpc-with-the-same-codec)

## Untraced server comparison

The same pbrs client used Prost on both ends. Each server-streaming call
sent one 1 KiB request and received four 1 KiB replies. We kept eight
calls in flight over a single plaintext loopback connection. Slots refer
to the server's response channel. Each launch started new processes.
Six blocks rotated the order of the original build, a repeat of that
same executable and an instrumented build. Each arm switched server
order across blocks.

| Slots | Server | First decode p99 | Completion p99 | Successful RPC/s |
| ---: | --- | ---: | ---: | ---: |
| 1 | pbrs | 467 µs | 601 µs | 27,012 |
| 1 | Tonic 0.14.6 | 540 µs | 646 µs | 28,043 |
| 8 | pbrs | 775 µs | 815 µs | 31,387 |
| 8 | Tonic 0.14.6 | 506 µs | 523 µs | 37,596 |

These are medians of six **stock** launches per row. Pairing within
each block, pbrs reached 0.838× Tonic throughput at eight slots
(0.814× on the repeat) and 1.006× at one (0.968× on the repeat).
None of the 24 untraced throughput pairs reached 1.5×. At eight slots,
Tonic delivered a lower first-reply p99 in 11 of 12 pairs.

This is a short diagnostic on a shared host. Each launch measured 2,048
calls with two Tokio workers per process on CPUs 0–3. All 147,456 calls
succeeded. The client checked status, count and message length, using
zero-filled bodies. The load was closed loop, so p99 depends on the
rate each pair achieved. Use the [larger samples](../grpc-endpoints-20261216/README.md)
for the main comparison.

## Traced calls

We joined all 49,152 traced calls to both sides of a single connection by
HTTP/2 stream ID. Within each launch, we ranked first-decode latency and
retained the slowest 21, breaking ties by stream ID. The table shows
medians in µs over those individual calls, grouped by server and whether
the native handler ran out of Tokio budget.

| Slots and handler | Calls | First decode | Start to server queue | Queue to admission | First poll to header submission | Header to DATA write | Last frame to decode |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 · pbrs | 126 | 882 | 221 | 60 | 8 | 149 | 28–36 |
| 1 · Tonic | 126 | 714 | 323 | 18 | 6 | 17 | 63–66 |
| 8 · pbrs, deferred | 32 | 921 | 34 | 109 | 644 | 39 | 31–36 |
| 8 · pbrs, no deferral | 94 | 1,094 | 94 | 79 | 9 | 60 | 123–126 |
| 8 · Tonic | 126 | 667 | 194 | 17 | 6 | 30 | 118–123 |

On the 32 deferred calls, the median gap between the exhausted poll
ending and the next poll was 633 µs. The other 94 calls still took a
median 1,094 µs to decode. Next, check whether those calls share a
connection poll with a stalled sibling or wait in the client before
the server ever sees a request. The native budget probe has no Tonic
equivalent here.

Each interval comes from one call on the same raw monotonic clock.
The medians do not add up to the median total. Header and DATA write
times use syscall starts. The first reply can cross several DATA frames.
For the write that finished the frame containing the end of that reply,
the range bounds the time to decode using syscall return and entry.
In 20 of 504 slow calls, the client decoded before the server recorded
the return. We kept those calls and bounded the lower interval at zero.

## How much did tracing change?

Each value is the median of six ratios to the untraced stock run in
the same block. Higher p99 means slower responses.

| Slots and server | Repeat first p99 | Traced first p99 | Repeat completion p99 | Traced completion p99 | Repeat RPC/s | Traced RPC/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 · pbrs | 0.940× | 1.283× | 0.899× | 1.387× | 0.975× | 0.777× |
| 1 · Tonic | 0.913× | 1.089× | 0.995× | 1.197× | 0.928× | 0.982× |
| 8 · pbrs | 1.051× | 0.961× | 1.069× | 1.048× | 1.054× | 0.966× |
| 8 · Tonic | 0.848× | 1.226× | 0.837× | 1.190× | 1.104× | 0.930× |

The native one-slot median throughput fell 22% under tracing. Even
repeating the very same native binary at eight slots moved first p99
from 0.56× to 5.47× across pairs. The cgroup reported no new throttling.
Use traced calls to select experiments. Test any proposed speedup with
the probes removed.

## Replay

From the repository root with Python 3.11 or later, the offline checks
validate the retained launch results, slow calls and first excluded rank.

```bash
set -euo pipefail
d=docs/evidence/rx-10o
python3 -B "$d/test_pair.py"
python3 -B "$d/test_summarize.py"
python3 -B "$d/summarize.py" --report "$d/compact.jsonl.gz"
```

A new capture needs Linux x86-64, a C compiler, Rust 1.100.0, cached
Cargo dependencies and protoc 35.1. Select four available CPUs. The
[build](build.sh) prepares temporary copies of both source trees. It
extends the [socket observer's](../rx-10k/socket.c) list of allowed
loopback test fixtures to include Tonic with the same codec and flags.
The [client probe](prepare_pair.py) records the stream assigned by the
transport and follows its owning task across thread changes.

```bash
out=$(mktemp -d)
python3 -B "$d/run.py" "$out" --dry-run
bash "$d/build.sh" "$out"
taskset -c 0-3 python3 -B "$d/run.py" "$out" --blocks 6 --count 2048
python3 -B "$d/summarize.py" "$out/paired-2048-6.jsonl.gz" "$out/compact.jsonl.gz"
python3 -B "$d/summarize.py" --report "$out/compact.jsonl.gz"
```

The [join](pair.py) rejects a second connection, missing or duplicate
IDs, incomplete replies, inconsistent wakes and impossible event order.
The [exporter](summarize.py) verifies every raw join before writing a
compact archive. It retains build hashes, per-launch metrics, counts and
relative timestamps for the tail. Full socket traces stay local.
