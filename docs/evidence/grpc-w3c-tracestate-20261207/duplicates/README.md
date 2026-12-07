# Duplicate tracestate keys through grpcio and native Rust

The native Greeter preserved the valid remote sampled parent on nine grpcio 1.84.0
loopback requests. The application received every physical metadata field in order.
With the fix, four requests containing a repeated full key among the first 32
members delivered empty span state. Before the fix, the server delivered those
duplicates to the span. The repeats included identical values, different values,
a repeat across fields, and a repeat at position 32. Three unique-key controls
preserved exact order and values, including similar multi-tenant keys and exactly
32 members. [Inputs and assertions](replay.py) · [Baseline](before.json) · [Candidate](after.json)

For two 33-member inputs, native extraction kept the unique first 32 entries.
The last member was a new key in one case and a duplicate in the other. Python
OpenTelemetry 1.46.1 dropped both over-limit lists and matched native extraction
in the other seven cases. A separate Rust caller injected application-owned
OpenTelemetry 0.31.0 state. It omitted the outgoing header on all four duplicate
and both over-limit lists while preserving the application state and exact
`traceparent`. The ten direct-injection controls include the digit-initial simple
key `7vendor`, which the fixed injector preserved. [Public Rust probe](probe.rs)

W3C Trace Context Level 1 combines repeated fields in order and requires unique
full keys with at most 32 members. Its grammar permits a digit-initial tenant
ID and requires a lowercase letter at the start of a simple key. The Level 2
Candidate Recommendation Draft also allows a digit-initial simple key.
Discarding an invalid list describes the observed peer policy. Inbound native
parsing retains its existing key grammar and 32-member truncation. [Level 1
field combination and grammar](https://www.w3.org/TR/2021/REC-trace-context-1-20211123/#combined-header-value)
· [Level 2 draft grammar](https://www.w3.org/TR/2024/CRD-trace-context-2-20240328/#key)

## Allocation cost per direct injection

| Valid members | Baseline requests | Fixed requests | Baseline bytes requested | Fixed bytes requested |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 4 | 1 | 150 | 55 |
| 1 | 10 | 4 | 239 | 92 |
| 3 | 16 | 6 | 419 | 168 |
| 16 | 55 | 19 | 1,613 | 674 |
| 32 | 103 | 35 | 3,117 | 1,314 |

The metered process constructed each span before measurement and confirmed emitted
bytes. It warmed up 64 times, counted 256 injections and checked that 512
injections doubled both totals. Two fresh processes per library gave identical
rows. A reallocation counts as one request for the full new size. This measures
public propagator injection into two string slots. RPC throughput, latency and
live heap usage remain unmeasured here. [Counter source](heap.rs) · [Baseline
totals](heap-before.tsv) · [Fixed totals](heap-after.tsv)

## Replay

From this directory, verify the recorded results with `sha256sum -c SHA256SUMS`
and `python3 verify.py`. Each arm records nine official Python propagator cases,
19 native public propagator cases and nine native server calls. The standalone
heap and TCP probes ran in two fresh processes each, and the combined replay's
TCP records matched the standalone captures. The source, full native libraries
and linked executables are identified by SHA-256 in [builds.json](builds.json).

To rerun on a checkout, use Rust 1.100.0, protoc 35.1, Python 3.12 and the
checkout's locked Cargo dependencies in the local cache. Install the pinned
Python packages in your test environment if needed. The helper builds the same
three external public callers. The recorded runs reused complete Cargo
development-profile libraries with `otel` and linked the caller binaries
directly with rustc. Compiler and dependency build settings can affect
allocation measurements.

```sh
repo=$(git rev-parse --show-toplevel)
fixture="$repo/docs/evidence/grpc-w3c-tracestate-20261207/duplicates"
work=$(mktemp -d)
python3 -m venv "$work/env"
"$work/env/bin/pip" install grpcio==1.84.0 protobuf==7.35.1 opentelemetry-api==1.46.1
bash "$fixture/build.sh" "$repo" "$work/candidate"
PYTHONPATH="$work/candidate" "$work/env/bin/python" "$fixture/replay.py" \
    "$work/candidate/server" "$work/candidate/fields" > "$work/actual.json"
diff -u "$fixture/after.json" "$work/actual.json"
"$work/candidate/heap" > "$work/heap.tsv"
diff -u "$fixture/heap-after.tsv" "$work/heap.tsv"
```

For the baseline, pass a checkout at `73738704d093cc9b01f2a3f277b5131d73bfeeab`
as the first argument to this copy of `build.sh`, add `--baseline` to
`replay.py`, and compare against `before.json` and `heap-before.tsv`.

## Release archive at 6cccf5a

All 37 tracing rows and both repeats of the five allocation measurements
reproduced the fixed results using an external Cargo application built from
the unpacked `pbrs-grpc 0.1.3` and `pbrs 0.2.4` archives. A second application
used default features for the rich-status and binary-log checks. The
machine-readable summary identifies both pairs of linked Rust libraries and
the replay scripts in the release handoff.
[Archive digests and results](archive-6cccf5a.json) ·
[Binary logs decoded from this archive](../../grpc-a16-header-budget-20261207/README.md#release-archive-at-6cccf5a)
