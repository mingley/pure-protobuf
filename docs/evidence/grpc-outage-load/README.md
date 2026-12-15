# Does opening another channel change retry traffic?

**Yes. For 32 failing unary calls, one channel sent 39 attempts and two
channels sent 46.** The two channels connected to the same address. Each
had seven retries available. The native client, grpc-go and grpcio all
showed this behavior with ordinary backoff and with fixed server pushback.

If you want workers to share one retry budget, configure a native `Channel`
once and [clone it](../../service-config.md#should-workers-share-a-channel).
Opening more channels also changes how successes restore the budget.

Dev-loop · Dec 15, 2026 · [Drivers at `d972a72`](https://github.com/mingley/pure-protobuf/commit/d972a72ddccb804ed8fba15e34acece7d6657ae1) · [Replay at `2efbe3b`](https://github.com/mingley/pure-protobuf/commit/2efbe3bab4ac014eab608bd18180636f6e4fa33c) · Runtime `a183337`

## What happens during recovery?

| Calls on the schedule | One channel | Two channels, alternating calls |
| --- | --- | --- |
| 0–31 always fail | 39 attempts | 23 attempts per channel |
| 32–47 succeed | 16 successes | 8 successes per channel |
| 48–49 fail on the first attempt | Both retry and succeed | Both return `UNAVAILABLE` |
| 50–61 succeed | 12 successes | 6 successes per channel |
| 62–63 fail on the first attempt | Both retry and succeed | Both retry and succeed |
| Total for 64 calls | 75 attempts, 32 successes | 80 attempts, 30 successes |

The policy starts with 16 tokens and restores one per success. A retryable
failure takes one token. Another attempt needs more than eight tokens
remaining. After the outage, sixteen successes can refill one empty bucket.
Split them evenly between two empty buckets and each reaches only eight.
The [A6 proposal](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#throttling-retry-attempts-and-hedged-rpcs)
describes throttling per server name. These results cover independently
configured channels in one process per client. They cannot guarantee a
single aggregate limit across channels, processes or SDKs.

## What we measured

Each run warmed the channel or channels with calls 98 and 99, then offered
one request every 6 ms with a 750 ms deadline from its scheduled start.
The grpcio server held each scheduled attempt for 10 ms. The policy allowed
three attempts for trailers-only `UNAVAILABLE`. Initial and maximum backoff
were 25 ms with a multiplier of two. Fixed pushback requested 25 ms.
The server used the request ID and attempt number to decide the outcome.

The [first capture](calls.json.gz) and [repeat](repeat.json.gz) each cover
three clients × two channel counts × two delay policies × three runs, plus
one control per client. Client order rotates. The second run reverses policy
order. Across the **72 main runs**, every one of the **4,608 scheduled calls**
reached a handler. The table above held in every run. The peak number of
simultaneous handlers ranged from 4 to 8 on one channel and 5 to 10 on two.
No attempts overlapped within a call.

**The runs failed the timing checks for a matched-rate comparison.** We used
a conservative [launch check](../../benchmark-contract.md#41-coordinated-omission-prevention)
on each run. We compared its worst dispatch lag with 10% of its median time
from scheduled offer to observed completion, counting even quick errors at
their actual duration. Twenty of 36 runs exceeded that threshold in the first
capture and 25 of 36 in the repeat. Eleven calls across the two captures
started at least one whole interval late. The repeat also contains a grpcio
run where a successful recovery handler finished 170 µs before the last
outage handler. The caller saw the success 603 µs before the failure.
The replay flags this overlap and excludes it from ordered recovery evidence.

## How to read the controls

Each client also ran a one-channel control with fixed pushback. Both captures
showed the same outcomes.

| Call | Injected condition | Observed result |
| --- | --- | --- |
| 0 | 65 ms deadline and 120 ms pushback | One handler returned `UNAVAILABLE`. The caller saw `DEADLINE_EXCEEDED` without a retry. |
| 12 | 18 ms queue hold with a 6 ms deadline | Expired before SDK dispatch. No handler. |
| 16 | 18 ms queue hold with the normal deadline | Dispatched late and reached the server. |
| 20 | Five protobuf bytes against a four-byte send limit | Each SDK returned `RESOURCE_EXHAUSTED` without a handler. |

The last control explains why HTTP/2 streams can outnumber calls that reached
the server. Each client reached 74 handlers including warmups. grpc-go opened
75 streams. For one stream it sent HEADERS followed by `RST_STREAM(CANCEL)`
without any request DATA.
The other two clients opened 74 streams. This tests a local send limit.
Admission under queue saturation remains open.

## Replay

Run from the repository root with Python 3.10 or newer. No network or SDK
installation is needed for the two stored captures.

```sh
ev=docs/evidence/grpc-outage-load
python3 -B "$ev/report.py"
python3 -B "$ev/report.py" "$ev/repeat.json.gz"
python3 -B "$ev/test_report.py"
```

The report includes the two warmups in HTTP/2 stream and byte counts.
Up/down bytes are medians per group including headers, control traffic and
forwarded teardown bytes, excluding TCP and IP. Peak concurrency and queue
and dispatch lag are maxima. The remaining timing and error columns count
calls, except `lagged` and `overlap` which count runs.

- `plan` records the offer offset, budget, queue hold and wire ID. `calls`
  records enqueue, dispatch, completion and status in ID order. A dispatch
  and status of `-1` means the generator expired the call.
- `handlers` records ID, connection port, previous-attempt header, entry,
  status, pushback in ms and exit. All timestamps are relative µs. Client
  and server clocks have separate origins. The queue measurement ends at
  SDK dispatch. It cannot isolate internal transport queueing.
- `wire` maps each port to completed stream IDs, request IDs, reply presence,
  header-only resets and total bytes. The relay checks each framed message
  and both stream endings before storing these summaries.

## Run live

Use the [pinned Python wheel setup](../grpc-outage-retry/README.md#replay)
through the `export PYTHONPATH` line. It sets `work` and `CARGO_TARGET_DIR`
and installs grpcio 1.84.0 with typing-extensions 4.16.0. We used Linux
x86-64, CPython 3.12.14, Rust 1.100.0, protoc 35.1 and Go 1.27.4 with
[grpc-go `dd51b1c90aaf`](../grpc-a2-dns-20261208/go.mod).

```sh
ev="$PWD/docs/evidence/grpc-outage-load"
python3.12 -B docs/evidence/grpc-a6-pushback-20261207/build_native.py --source "$ev/native.rs" "$work/native"
(cd docs/evidence/grpc-a2-dns-20261208 && go build -mod=readonly -o "$work/go-client" "$ev/peer.go")
python3.12 -B -S "$ev/report.py" --capture "$work/native" "$work/go-client" "$work/load.gz"
python3.12 -B -S "$ev/report.py" "$work/load.gz"
```

[Native client](native.rs) · [Go client](peer.go) · [Python client, relay and service](load.py) · [Report](report.py) · [Earlier synchronized waves](../grpc-outage-retry/README.md)
