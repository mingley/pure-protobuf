# Skipping the final empty receive and flush

**SV-09d · held, December 16, 2026.** The [trial](candidate.patch) detects
the end of a closed, empty response channel once every permit returns.
It leaves the reset poll and Tokio budget charge in place. Removing [one
receive and flush](edges.jsonl) per call saved less than 1% of instructions
on the four-reply workloads. This falls below the 2% local gate.

| Queue depth | Baseline instructions/RPC | Trial instructions/RPC | Change | Allocations / bytes per RPC in both |
| --- | ---: | ---: | ---: | ---: |
| 8 | 39,409 | 39,098 | −0.79% | 14 / 19,844 |
| 1 | 58,004 | 57,667 | −0.58% | 17 / 21,690 |

The [probe](probe.patch) uses a spawned producer, native client and server,
Prost and four 1 KiB replies. Compare the [original](base-burst-32-1024-0.svg)
and [trial](terminal-burst-32-1024-0.svg) profiles. Median slopes across
three repetitions use 32 and 128 calls for [instructions](cg.jsonl), 32
and 512 for [allocator counts](count.jsonl), after eight startup calls.
The measured future stayed at 4,272 bytes. All 20 [stack checks](check.jsonl)
on 104 KiB workers and 20 [existing integration tests](tests.log) passed.
The private test in the held patch was not run. This local profile measures
neither wall latency nor a Tonic comparison. The [first-response
comparison](../grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear)
points to earlier work in the request.

## Replay

Use Rust 1.100.0 and the [SV-09a setup](../sv-09a/README.md) with
Valgrind 3.24. The driver extracts [`141f243`](https://github.com/mingley/pure-protobuf/commit/141f2434e892f9ac433e24653ef02e51634e0c57)
and applies the patch only inside the scratch directory. Change CPU 2 if needed.

```sh
root=$PWD
d=docs/evidence/sv-09d
(cd "$d" && python3 -B gate.py)
out=$(mktemp -d)
cp -R "$d/." "$out/"
(cd "$out" && root="$root" CPU=2 taskset -c 2 bash replay.sh)
```
