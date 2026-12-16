# Client allocations with a deadline

On [December 16, 2026](https://github.com/mingley/pure-protobuf/commit/4ded6a860eca8ae4e30d72a4955a55b2466a7d26)
the native client used one fewer allocation for a five-second deadline
and two fewer for an eight-digit microsecond deadline. The timeout
now goes straight into a nine-byte stack buffer before the HTTP header
copies the bytes. Unit selection, rounding up and saturation are unchanged.

## Complete calls

The following client counts are per RPC for 54-byte messages.
Both 54-byte and 1,024-byte results include all four native Channel RPC
shapes. Upload means client streaming, download means server streaming.
Each pair shows the original client and the new one.

| Call | No deadline | 5 seconds | 12,345,678 µs |
| --- | ---: | ---: | ---: |
| Unary | 4 → 4 | 10 → 9 | 11 → 9 |
| Upload | 6 → 6 | 12 → 11 | 13 → 11 |
| Download | 7.02 → 7.02 | 14.02 → 13.02 | 15.02 → 13.02 |
| Bidirectional | 9.02 → 9.02 | 17.02 → 16.02 | 18.02 → 16.02 |

[Totals](paired.jsonl) · [Per-call medians](summary.jsonl) · [Toolchain and hashes](hashes.txt) · [Timeout tests](unit.log)

Across 48 cases we alternated three pairs of separate processes,
32 or 128 whole calls per window after eight warmups, for 11,520
measured RPCs per build. All three allocation totals matched per
case. The two deadlines saved 8 and 24 requested bytes per RPC.
All 16 deadline-free controls matched. The unchanged loopback
server checked the received timeout. The public encoding and new
header matched across 100,016 durations.

A [separate unary profile](cg.jsonl) includes the eight warmups.
For five seconds the client used 35,646 → 35,436 instructions per
call. This single pair accepts elapsed budget under instrumentation.
[Before](base-unary-32-54-5000000-0.svg) · [After](candidate-unary-32-54-5000000-0.svg).
These results do not measure throughput, tail latency, long streams
or the optional Tonic adapter.

## Reproduce

CL-09b, local dev-loop. Use Linux x86-64, Rust 1.100.0, protoc 35.1,
Valgrind 3.24, GNU patch and Python 3.12. Run from the repository root.
The [script](compare.sh) isolates the four changed client files against
`d42169f` and keeps the server fixed. Adjust CPU 4 for the host.

```sh
export root=$PWD
d=$(mktemp -d)
cp -R docs/evidence/cl-09b/. "$d/"
(cd "$d" && taskset -c 4 bash compare.sh)
cmp "$d/paired.jsonl" docs/evidence/cl-09b/paired.jsonl
cargo test --locked -p pbrs-grpc --lib timeout::tests
cargo test --locked -p pbrs-grpc --features tonic --test tonic_transport
```

The [isolated header comparison](isolated.sh) links against the same
HTTP library. Its [before](base-isolated.svg) and [after](candidate-isolated.svg)
profiles include allocation instrumentation. Reverting this change
restores the intermediate string without changing the public API.
