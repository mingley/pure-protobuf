# What does one streaming RPC cost the native server?

**SV-09a · local dev-loop · December 16, 2026.** Returning the completed
handler result directly to the writer saved one server allocation per
upload (12.5%) and per bidirectional call (11.1%). Both versions keep the
inbound state and suspended read on the heap. The experiment leaves the
transport, schema, codec and client unchanged.

Each upload sends one message, half-closes, and receives a verified unary
reply. Each bidi call also verifies the end of its reply stream. Unary and
one-reply server streaming exercise the unchanged paths. This measures
**whole new RPCs**. SX counts exchanges on existing streams, so its stream
throughput does not include this handoff.

## Server costs per complete call

Each pair lists baseline → candidate. The 54-byte and 1,024-byte inputs
saved the same number of requested bytes per call. The table shows the
54-byte case. See [allocation totals](count.jsonl), [Callgrind instruction
totals](cg.jsonl) and [build hashes](hashes.txt).

| Method | Allocations | Bytes requested | Boxed future bytes | Instructions |
| --- | ---: | ---: | ---: | ---: |
| Upload | 8 → 7 | 9,085 → 8,421 | 3,424 → 3,408 | 26,037 → 25,465 |
| Bidi | 9 → 8 | 13,253 → 12,565 | 3,360 → 3,360 | 27,905 → 27,760 |
| Unary control | 5 → 5 | 7,453 → 7,453 | 3,408 → 3,408 | 22,827 → 22,657 |
| Server-stream control | 8 → 8 | 12,749 → 12,749 | 4,344 → 4,344 | 27,550 → 27,352 |

Callgrind recorded 80 → 40 direct allocator calls from each streaming
dispatch method over 40 RPCs. Compare [upload before](base-upload-32-54-0.svg)
and [after](compact-upload-32-54-0.svg), [bidi before](base-bidi-32-54-0.svg)
and [after](compact-bidi-32-54-0.svg). The [local check](audit.py) requires
at least 2% fewer allocations for each target, no increase in boxed
future size and no regression over 2% on measured allocation, byte or
instruction costs. All cells passed those checks.

**Stack tradeoff.** On this build the [poll function prologues](frame.jsonl)
reserved 704 more bytes on upload and 3,856 more on bidi. The
[Massif peak across all threads](stack.jsonl) rose by 19,712 bytes in
every shape, including controls. The benchmark's main function alone
reserved 18,624 more bytes. These process totals cannot isolate stack use
per RPC. Both versions passed [all four shapes on a 100 KiB worker
stack](check.jsonl). Both overflowed a 96 KiB stack on the first bidi call.
The threshold depends on compiler, flags, payload types and handler.

**Timing remains inconclusive.** In [five alternating pairs](time.jsonl),
upload throughput rose from 23.3k to 31.7k RPC/s and bidi fell from 28.2k
to 27.7k RPC/s. Median p99 moved from 107 to 84 µs and 98 to 92 µs
respectively. The unchanged server-stream control varied by 26% between
arms on the shared host. Repeat timing under isolated load before making
speed or CPU claims.

## Reproduce

From the checkout containing this change, copy this directory to a
temporary directory outside the source tree. Set `root` to the absolute
path of that checkout and run `bash compare.sh` in the copy. The script
extracts [the baseline](https://github.com/mingley/pure-protobuf/commit/02bdb9dc225729ac5deb47cb9ce645f902c709a7)
and replaces only `pbrs-grpc/src/server/rpc.rs` for the second build.
The candidate file's SHA-256 is
`194769558a685e15ca534d2c41766d3488a0a5a20a45044e9ed00eb21e7725dc`.
Builds use Rust 1.100.0, the workspace lockfile, default features,
`--release`, opt-level 2, 16 codegen units and Cargo LTO false. The
local host was x86-64 Linux, AMD EPYC 9V74 with protoc 35.1.

The [probe](probe.rs) starts the production Router on localhost HTTP/2
and a separate, fixed baseline client, each on a current-thread Tokio
runtime. The server records the size of the actual boxed future returned
by `Service::call_boxed` for each method. One fresh process pair and
connection serve 8 warmups plus N sequential calls. Width counts bytes in
the request string before protobuf framing. All replies and call counts
must match. The server allocation pass uses the workspace
[proof allocator](../../../tests/proof/codec_benchmark/src/main.rs).
Subtract the 32-call totals from the 128-call totals and divide by 96,
then take the median across three repeats. This removes fixed process and
connection costs and counts successful allocations and reallocations,
including requested sizes. Timings are excluded from instrumented runs.

Use Linux with Valgrind 3.24, binutils and taskset. The collector pins
both sides to CPU 3 for resource checks. Timing uses separate cores with
no allocator instrumentation or Valgrind. The client checks each reply
and measures successful calls including terminal status. Server and
client CPU values in [the samples](time.jsonl) are process nanoseconds
per RPC including warmups. Latencies are nanoseconds. Throughput counts
only the 12,000 measured RPCs per process pair.

```sh
# Inspect the recorded measurements without rebuilding.
python3 audit.py count.jsonl cg.jsonl stack.jsonl time.jsonl
# In the temporary copy after compare.sh, repeat the timing screen.
python3 run.py time base compact --op upload bidi unary download \
    --n 12000 --rep 5 --client 0 --server 3 > repeat.jsonl
python3 audit.py repeat.jsonl
```

## Compatibility checks

At [`853f2df`](https://github.com/mingley/pure-protobuf/commit/853f2df652b9b653a7fe8ed7b6a24873a13f4882)
the integrated HTTP/2 paths passed the following local interop matrices.
These use debug binaries for correctness. The grpc-go runs include the
native self-check as well as both directions with the Go peer. The
Tonic run covers both message codecs and both client/server directions.

| Script | Passed | Unsupported | Failed or retried |
| --- | ---: | ---: | ---: |
| `scripts/grpc-interop.sh` | 46 | 8 | 0 |
| `scripts/grpc-interop.sh --use-tls` | 46 | 8 | 0 |
| `scripts/grpc-interop-tonic.sh` | 54 | 18 | 0 |

The Go peer was `dd51b1c90aaf` on Go 1.25.3. Tonic was 0.14.6.
The suites mark peer compression limitations and Tonic's missing
client-side mid-stream cancellation control explicitly. Use the
scripts above to build and run both sides. To rerun with existing
binaries, use `--skip-build` and the paths in each script.
