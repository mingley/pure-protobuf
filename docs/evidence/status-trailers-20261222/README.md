# Sending the final gRPC status

[Regression logs](regressions.txt) · [Focused checks](focused.txt) · [All selected tests](tests.csv) · [Interop](interop.csv) · [Allocation counts](allocations.csv) · [Replay](replay.sh)

The [tested source](https://github.com/mingley/pure-protobuf/commit/d5af1cd1d4cc66517c201f519b28bf1e1186bee4)
preserves the producer's final status in native and Web streams.
On success, response trailers precede producer values for a repeated
key. On failure, only producer fields are sent. A response may mark a
key as sensitive without providing its value. That mark also covers a
value the producer supplies later.

| Check | Before | After |
|---|---|---|
| Successful producer with a message, metadata and retry pushback | Only `grpc-status: 0` | All fields arrive |
| Both sources set `x-final` | Only the response value | Response value followed by producer value |
| Only the response marks a producer key sensitive | Plain value in the server log | Redacted in the log, original on the wire |
| Non-OK producer fills the map | Stream reset | `RESOURCE_EXHAUSTED` |
| Oversized error before the first reply | Native log said `ABORTED` while the wire said `RESOURCE_EXHAUSTED`. Web peer saw a reset. | Native log matches the wire. Both Web modes receive a complete error. |

These are successive regression tests. The first two ran at
[01e50ef71](https://github.com/mingley/pure-protobuf/commit/01e50ef711b8ae81caa6d96bd3de3950ccb967e2),
the next two at [929cb886c](https://github.com/mingley/pure-protobuf/commit/929cb886cc954ebe8c00ca7d0ab2b272974f3582)
and the last at [acc6044cc](https://github.com/mingley/pure-protobuf/commit/acc6044ccffad387590f74854151a5c022bb880f).
The tests use the public streaming API and read the raw HTTP/2 fields
or Web body. The large cases check the local HTTP header map capacity
of 24,576 distinct names. A peer may advertise a lower header limit.
Tests also cover combined metadata that fills the map before protocol
fields or CORS defaults can be added.

## Web trailer allocations

The old encoder copied the completed trailer block behind a five-byte
prefix. The new encoder sizes the block with checked arithmetic and
writes each line into the final frame. Plain success uses static bytes.
Native trailers-only replies now write directly into their final headers.

| Status input | Frame bytes | Allocation requests before → after | Requested bytes before → after |
|---|---:|---:|---:|
| Plain success | 21 | 5 → 0 | 162 → 0 |
| Message only | 44 | 9 → 6 | 799 → 722 |
| Pushback only | 49 | 6 → 3 | 782 → 705 |
| Metadata only | 33 | 6 → 3 | 766 → 689 |
| Error with details | 104 | 12 → 7 | 1,127 → 786 |
| Repeated values | 137 | 13 → 8 | 1,448 → 1,107 |
| Large trailer | 8,681 | 24 → 13 | 40,347 → 14,995 |

The [test-only probe](allocations.patch.gz) counts calls to the system
allocator on the current thread, including reallocations at their new
requested sizes. It checks exact bytes against an independent formatting
of the gRPC fields. All 64 repetitions per input agreed within each
build. The CSV also isolates assembly from already prepared fields.
Those eight cases each took one allocation after the change.

Compared [0d670ef50](https://github.com/mingley/pure-protobuf/commit/0d670ef50eb1589a3d7be159a4a3e386ae91c20a)
with [e12985b2c](https://github.com/mingley/pure-protobuf/commit/e12985b2c8cb909c4e9c0b6922940e827c5e3069)
on Linux x86-64 using Rust 1.100.0 in the test profile. The later
rejection and CORS changes leave these encoder functions unchanged.
Counts exclude input construction, text-mode base64, socket writes and
client work. End-to-end Web throughput and tail latency remain
unmeasured.

## Native server

[All ten cases](cases.md) · [320 windows](samples.jsonl.gz) · [Build and run](compare.sh)

Keep the change for correctness. [Paired throughput](cases.md#paired-ratios)
exceeded both copies of the old server on empty, generated unary
and ping-pong. Empty and ping-pong each beat the first control in only
four of eight blocks. Generated unary ranged from 0.952× to 1.107×
against that control across the two CPU placements. Unary, TLS,
server streaming and upload each lost to one copy of the old server
and beat the other. Against Tonic, stream throughput was 0.998×,
stream server CPU per success was 1.023× and ping-pong p99 was 1.068×.

| Load | Offered per arm | Corrected OK | Failed after dispatch | Dropped by client | Before OK | Repeat OK | Tonic OK |
|---|---:|---:|---:|---:|---:|---:|---:|
| Constant | 100,000 | 97,925 | 0 | 2,075 | 98,944 | 98,233 | 97,408 |
| Delayed | 65,008 | 63,777 | 1,062 | 169 | 63,975 | 62,182 | 64,550 |
| Overload | 250,000 | 195,014 | 19,819 | 35,167 | 201,796 | 201,277 | 200,938 |

Overload p99 was 1.604× the old server, 1.231× the repeat and 1.810×
Tonic in paired medians. First-reply p99 on delayed calls lost to the
first control in every block. All 96 scheduled windows failed the
delivery or generator-lag check. Treat these as observed regressions
to investigate. The runs cannot establish their cause or a capacity
limit.

The [baseline](https://github.com/mingley/pure-protobuf/commit/44a9faae56fb6ea95b30c313eb685698d9f66859)
served `before`, `repeat` and Tonic 0.14.6. The [corrected server](https://github.com/mingley/pure-protobuf/commit/d5af1cd1d4cc66517c201f519b28bf1e1186bee4)
served `after`. Every arm used the same baseline Tonic client. Both
sides used Prost 0.14.4 except the native servers in `generated`,
which used pbrs. The native cases use HTTP/2 directly. They do
not exercise the Web encoder.

Local Linux x86-64, AMD EPYC 9V74, Rust 1.100.0 and locked release
builds. The [driver](../registration-20261220/load.py) rotates four
arms over eight blocks. Each arm starts a fresh client and server with
two Tokio workers apiece. CPU pairs swap on alternate blocks.
[Case definitions](../registration-20261220/) give the concurrency,
sizes and scheduling rules. The driver checks every offer and the
full response body. Completion latency includes failed RPCs, omits
client drops and includes scheduling lag. First responses can include
calls that fail later. The [budget comparison](../server-readers-20261222/)
examines the different server framing limits separately.

Run from the repository root on Linux with CPUs 0–3 available.

```bash
d=docs/evidence/status-trailers-20261222
python3 -B docs/evidence/registration-20261220/report.py "$d/samples.jsonl.gz" | cmp - "$d/cases.md"
bash "$d/compare.sh" "$(mktemp -d)/servers"
```

## Verification

2,499 default-feature tests across 18 targets and 1,236
all-feature tests across five targets passed. Some cases run in both
profiles. The [replay script](replay.sh) runs them and the allocation
checks from the repository root with a new scratch path.

```bash
d=docs/evidence/status-trailers-20261222
bash "$d/replay.sh" "$(mktemp -d)/run"
```

The [first HTTP/2 run](current-h2-soak-first.json.gz) stopped in cycle
three with [DeadlineExceeded](first-failure.txt). Its last sample showed
12 messages produced during the intentional pause, the same as in the
two completed cycles. It did not record how many replies the client
read before the timeout. The largest interval between samples from
the 50 ms process sampler was 70.6 ms here and 86.6 ms in a passing
repeat. That alone cannot identify the cause.

The [60-second repeat](current-h2-soak.json.gz) used the identical
binary, process limits, seed, 1 KiB stream window and 300 ms deadline.
It completed 136 cycles. The [separate mixed campaign](grpc-resource-campaign.json.gz)
completed 18 cycles with a 3 s deadline. Active streams, byte charges and
byte tokens returned to zero at all completed drains in these debug runs.
These short checks leave the [24-hour qualification](../../resource-campaign.md)
open. Repeat with `python3 scripts/current-h2-soak.py` and
`python3 scripts/grpc-resource-campaign.py` using
`--source "$(git rev-parse HEAD)" --duration 60 --build-profile debug --output "$out"`
with a separate fresh output path for each run.

The [older server](https://github.com/mingley/pure-protobuf/commit/44a9faae56fb6ea95b30c313eb685698d9f66859)
finished [all 133 cycles](base-reader.json.gz) in a separate run.
A [test-only follow-up](https://github.com/mingley/pure-protobuf/commit/0a5936bf16d7679e7fd6f2df973e00f34141d951)
records elapsed time, the actual pause, received and produced counts
and the longest and final gaps between reads on failure.
The [instrumented check](clock-reader.json.gz) also completed 132 cycles.
All reader checks used the same process limits and requested 60 seconds.

The [peer results](interop.csv) include 194 passes and 32 unsupported
cases. The first 190 outcomes match the [earlier runs](../control-frames-20261220/interop.csv).
All 36 C++ combinations passed in both the earlier and current checkouts,
including the eight compression cases. Each direction ran once per case.
The [retry check](retry.txt) took nine attempts for seven logical calls
on each implementation. The separate [upstream probe failures](../control-frames-20261220/README.md#interoperability)
remain open.

Use the [same Go, Tonic and local peer setup](../registration-20261220/checks.md#interoperability)
and [pinned C++ peer](https://github.com/grpc/grpc/commit/d1487957db6658bc532b72871775148229836627).
The [binary hashes](binaries.sha256) identify the local executables.
For this interoperability run the C++ peers used C++17, `-O0 -g0 -DNDEBUG`,
system OpenSSL and zlib. With the peer executables in `GRPC_INTEROP_CPP_BIN_DIR`,
run `bash scripts/grpc-interop-cpp.sh --skip-build --max-attempts 1`.
These peers were used for compatibility only.
