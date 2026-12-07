# Repeated W3C tracestate fields over grpcio

Ten loopback unary calls through grpcio 1.84.0 checked the official Python
OpenTelemetry 1.46.1 W3C propagator. The client sent repeated metadata keys.
The service captured each value in arrival order and passed the complete
carrier through `TraceContextTextMapPropagator.extract` and `inject`.

Splitting `first=one,9a-_*/@sys-name=left~right~,last=~` across two HTTP/2
field values produced the same three entries, in the same order, as one
combined field. Reversing the input order reversed the output order. The
SDK ignored empty fields between valid members and preserved the valid remote
parent in every case. These behaviors cover W3C field combination, punctuation
in tenant identifiers and the inclusive upper bound of the printable value
range. [W3C field ordering](https://www.w3.org/TR/trace-context/#tracestate-header-field-values) ·
[Key and value grammar](https://www.w3.org/TR/trace-context/#list-members)

The Python propagator accepted a 241-character tenant, 14-character system
identifier and 256-character value of tildes. It discarded the entire list
when given a duplicate key, a digit-initial simple key or system identifier,
a 242-character tenant, or a 15-character system identifier. These last cases
describe this peer’s invalid-input policy. [OpenTelemetry propagator](https://github.com/open-telemetry/opentelemetry-python/blob/v1.46.1/opentelemetry-api/src/opentelemetry/trace/propagation/tracecontext.py)
· [OpenTelemetry parser](https://github.com/open-telemetry/opentelemetry-python/blob/v1.46.1/opentelemetry-api/src/opentelemetry/trace/span.py)

The pinned Rust OpenTelemetry 0.31.0 public `TraceState::from_key_value`
accepts a 13-character system identifier and rejects a 14-character one.
The independent [Rust constructor probe](boundary.rs) also checked the
15-character negative control. The wire test here used grpcio and Python
OpenTelemetry at the receiving endpoint. [Rust dependency validator](https://docs.rs/opentelemetry/0.31.0/src/opentelemetry/trace/span_context.rs.html#24-52)

A generated native client sent the same two metadata fields to the native
server. At `dc94741` the recorded parent contained only `first=one`.
The corrected server retained all three members in order. The public Rust
propagator also kept the 32-member cap across fields and preserved valid
neighbors of an unsupported key. For equivalent one-field inputs with
three or 32 members, the new parser reduced heap requests from 14 to 9
and 133 to 70. Requested bytes rose by four in the three-member case.
[Native TCP regression](../../../pbrs-grpc/tests/otel_trace.rs) ·
[Allocation measurements and matched inputs](allocations/README.md)

A grpcio client also called the native generated Greeter with
`ServerTracing` enabled. Across 36 calls the old and fixed servers saw
the same raw metadata. The fixed tracer delivered every supported member
to the application's span in order, including members after an empty
field or an unsupported key. [Cross-language captures and replay](grpcio-native/README.md)

The next test covered repeated vendor keys and application-created
OpenTelemetry contexts. The native server preserved the valid parent on
all nine grpcio calls. Duplicate keys within the retained vendor list
discarded that list. Injecting a 32-member valid application context used
35 heap requests and 1,314 requested bytes, compared with 103 and 3,117.
[Duplicate-key wire cases, allocation counts and replay](duplicates/README.md)

## Replay

Use Python 3.12 in a scratch environment. The public API package contains the
W3C text propagator and does not require a tracer exporter.

```sh
work=$(mktemp -d)
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install grpcio==1.84.0 opentelemetry-api==1.46.1
fixture=docs/evidence/grpc-w3c-tracestate-20261207
"$work/venv/bin/python" "$fixture/peer.py" > "$work/actual.jsonl"
diff -u "$fixture/actual.jsonl" "$work/actual.jsonl"
```

The [captured records](actual.jsonl) include the received field list, parsed
entries and reinjected field for every case. Invalid controls can also produce
diagnostic messages on standard error.
