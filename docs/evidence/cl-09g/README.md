# How much does a minimal grpc-go reply cost the Rust client?

**CL-09g · December 16, 2026 · baseline only.** With one unary call in
flight, the native Rust client allocated two metadata boxes per RPC,
one for initial metadata and one for trailers. The decoder also allocated
about four times per RPC to clone HTTP/2 header maps. Both costs appeared
on plaintext and TLS. This study identifies work to test.

## What was on the wire?

An [independent HTTP/2 client](shape.cjs) sent the 54-byte SX Small
payload three times on one connection per transport. Each reply echoed
the exact 59-byte gRPC frame. [All six decoded responses](shape.jsonl)
had HTTP status 200 and only `content-type: application/grpc` in the
initial fields. Trailers contained `grpc-status: 0` and an empty
`grpc-message`. This probe checked the server's response shape separately
from the Rust client profile.

## Allocation sites

[Valgrind DHAT](https://valgrind.org/docs/manual/dh-manual.html) ran
only on the generated Rust client. It counted allocation requests across
each process lifetime, including connection setup, warmup and drain.
The generated client decoded and re-encoded every reply, checked it
against the input and verified final gRPC status.

| Transport | Warmup | Measured calls | Total frames | Initial metadata boxes | Trailer boxes | Map clone allocations | Map clone bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Plaintext](h2c.dhat.gz) | 3 s | 545 | 2,164 | 2,164 | 2,164 | 8,652 | 813,288 |
| [TLS](tls.dhat.gz) | 12 s | 648 | 6,631 | 6,631 | 6,631 | 26,520 | 2,492,880 |

Each [box](../../../pbrs-grpc/src/wire/frame_reader.rs) requested 48 bytes.
For N frames, the [decoder](../../../pbrs-grpc/src/h2_backend/frame/headers.rs)
map clone stacks accounted for 4 × (N − 1) allocations and 376 × (N − 1)
requested bytes. The stacks combine initial fields and trailers, so these
counts cannot be attributed to either individual block.

The denominator is the count of 59-byte allocations in `SegSink::reserve_new`,
cross-checked against both metadata sites. The [plaintext](h2c.json) and
[TLS](tls.json) reports count only the one-second post-warmup window.
Each reported zero errors. The saved DHAT dumps shorten only local paths
to the executable, fixture and certificate. Earlier TLS startup attempts exceeded the
one- and three-second warmup limits under DHAT. A shorter plaintext
pilot is excluded. The launcher tag `pass=time` identifies the client
mode. No durations, rates or latency percentiles from profiling enter
the [SX comparisons](../sx-client-go/README.md).

## What to test next

Evaluate the [unbuilt prototype](bare.patch) in a separate checkout.
It gives only exact, non-sensitive, single-field gRPC responses a
dedicated per-thread spare map. The [existing pool](../../../pbrs-grpc/src/h2_backend/header_pool.rs)
expects a second field advertising compression. Keep trailers separate
because an empty `grpc-message` is still a second field.

- Test an independent peer alternating plain responses with Date, a custom
  header, duplicate Content-Type, different compression offers, binary
  metadata and non-OK status. Verify no cross-call leakage after worker
  handoff, reconnect, cancellation or a cold cache.
- Repeat both profiles with a fixed server. Check total allocation requests
  and bytes as well as individual stack names. Compiler inlining can move
  allocations. Test a single call and concurrent calls, including retained
  memory when a worker goes idle.
- Only compare speed with profiling off, balanced client orders, spare
  server capacity and matched load. Report tails and errors.

## Replay and reproduce

From the repository root, replay the two saved profiles with Python 3.10
or newer. This starts no servers.

```sh
d=docs/evidence/cl-09g
python3 -B "$d/replay.py"
```

The [pinned Rust and Go executables](../sx-client-go/binaries.sha256)
came from [`d4465f7`](https://github.com/mingley/pure-protobuf/commit/d4465f741da3aa18d80d0d60659437424d550126).
The client sources under `bench/sx/client/src` and `pbrs-grpc/src` match
[`574b01d`](https://github.com/mingley/pure-protobuf/commit/574b01d915c824591d25639a51a794d9dba575d5).
Use the same [reconstructed SX inputs and build](../sx-client-go/reproduce.md).
The saved run used Linux x86-64, Valgrind 3.24.0, one connection, one
CPU per process, one client thread and the repository's localhost test
certificate. Set `SX_GRPC_DIR` and `GRPC_BENCH_ROOT` as in the build
instructions. With Node.js, Bash, `ss` and Valgrind available, capture
to a fresh folder outside the checkout.

```sh
out=$(mktemp -d)
SCPU=2 CCPU=3 PORT=51474 bash "$d/capture.sh" "$out/run"
python3 -B "$d/replay.py" "$out/run"
```

The [capture](capture.sh) checks payload identity and records both executable hashes.
To profile a candidate against the same server, set `CLIENT_BIN` to its absolute path.
Allow longer warmup on slower machines. Profile counts vary with host
speed. Keep the client count and complete frame count separate.
