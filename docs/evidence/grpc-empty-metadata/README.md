# What does empty gRPC metadata cost?

**Cloning untouched metadata fell from 21.55 to 2.52 ns of CPU.**
A new request or response used to take a reference to a global empty
map. Cloning its metadata copied the empty map into a fresh box.
The updated `pbrs-grpc` skips both steps until headers are needed.

[Benchmark overview](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Before](base.json) · [After](trial.json) · [Paired samples](cpu.json) ·
[Interoperability](interop.json) · [Replay](#replay)

## Public API costs

Local dev-loop, December 16. Compare the same operation across two
`pbrs-grpc` builds. These API calls isolate one cost on the client
and server. [Endpoint throughput and latency](../grpc-endpoints-20261216/README.md)
use separate builds with a fixed codec.

| Operation | Median CPU ns | Paired change | Faster pairs | Instructions | Requests/bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| `new` | 4.06 → 1.95 | -52.0% | 24/24 | 33 → 21 | 0/0 |
| `clone` | 21.55 → 2.52 | -88.2% | 24/24 | 265 → 35 | 1/96 → 0/0 |
| `request` | 11.25 → 10.86 | -2.2% | 18/24 | 123 → 111 | 0/0 |
| `response` | 15.03 → 9.59 | -36.7% | 24/24 | 119 → 92 | 0/0 |
| `copy_edit` | 88.78 → 82.34 | -6.4% | 21/24 | 1404 → 1341 | 5/762 |
| `insert` | 96.33 → 82.27 | -15.0% | 23/24 | 1448 → 1327 | 5/778 → 5/762 |
| `empty_get` | 10.80 → 3.67 | -65.8% | 24/24 | 199 → 54 | 0/0 |
| `is_empty` | 0.69 → 0.56 | -16.3% | 23/24 | 11 → 11 | 0/0 |
| `present` | 4.22 → 3.89 | -7.0% | 22/24 | 69 → 66 | 0/0 |
| `get` | 21.41 → 21.43 | +0.3% | 12/24 | 404 → 396 | 0/0 |
| `binary` | 51.26 → 50.47 | -1.3% | 20/24 | 841 → 835 | 1/3 |
| `copy_get` | 91.50 → 91.00 | -1.2% | 15/24 | 1190 → 1188 | 3/336 |
| `set` | 123.96 → 119.67 | -1.9% | 17/24 | 1645 → 1652 | 5/345 |
| `mixed` | 28.68 → 28.75 | +0.3% | 10/24 | 453.048 → 450.22 | 0/0 |
| `reserved` | 6.26 → 5.45 | -14.9% | 24/24 | 91.918 → 66.787 | 0/0 |

## Why the empty clone changed

The [original profile](base.svg) spent 65,000 of 265,037 instructions
in `HeaderMap::clone` and 41,000 in `malloc` over 1,000 calls.
[After the change](trial.svg), neither appears under the loop and
its inclusive count is 35,035. An empty clone no longer allocates.
The wrapper results include other costs, so the improvement for
`Request::new` is much smaller than for `Metadata::new`.

An earlier trial that dispatched on the first byte slowed reserved
lookups by 21% in a local screening run. The final filter handles
pseudo-headers and the `grpc-` prefix, then checks only names of the
right length. It compares four bytes at a time, folding ASCII case
only at letter positions. Reserved lookups improved in all 24 pairs.
Populated text and mixed-key reads were essentially flat. The largest
instruction increase was 0.43% on `set`. No case added a heap request.

We repeated the same schedule on [CPU 3](placement.json) while a
documentation build ran on other CPUs. The same binaries took 21.56
and 2.52 ns to clone, and 15.12 and 9.58 ns to construct a response.
Reserved names took 12.9% less CPU and mixed lookups 0.25% more.
Neither run recorded cgroup throttling. Both used the same host.

`new`, `clone`, `request` and `response` include dropping the returned
object. The wrappers carry a `u32`. `insert` adds the first value,
`copy_edit` first clones an empty instance and `set` replaces a value
on a populated copy. `present` runs `is_empty()` on a populated map.
`get` reads text, `binary` decodes three bytes and `copy_get` clones
populated metadata and checks the result of an ASCII read. `mixed`
looks up 16 application keys, including names similar to protocol
headers. `reserved` rejects 16 names on a map with user headers.
The unit tests also check received headers that contain reserved keys.

## Method

The [probe](probe.rs) uses a private binary in the locked `rpc-bench`
workspace with thin LTO and one codegen unit. Both builds used Rust
1.100.0 on one Linux x86-64 AMD EPYC 9V74 host. For each operation
[timing.py](timing.py) ran 24 adjacent process pairs on CPU 2, half in
each order. Each process warmed up for 2,000 calls. The table shows
separate medians and the median within-pair CPU change. A small
difference can reflect code placement or host noise. The raw data
also includes wall time.

[counts.py](counts.py) profiles only the loop. Instructions are the
difference between 2,000 and 1,000 calls under Callgrind 3.24, divided
by 1,000. For the two rotating lists this weights the first eight keys
62 times each and the last eight 63 times each. Timings cover complete
cycles. A separate counting build measures successful heap requests
and requested bytes per call over 1,000 calls, including reallocations.
`Metadata` stayed at 32 bytes and `Response<u32>` at 312 bytes here.

The base was [`8f86430`](https://github.com/mingley/pure-protobuf/commit/8f86430a5cf58a25b4b008b655ee3b75e8a60ff2).
The [updated runtime at `5e618c5`](https://github.com/mingley/pure-protobuf/commit/5e618c567049d4181fb09a43b06d6dd286302bf3)
matches the timed library source. A later edit corrected a test
expectation for pseudo-headers beginning with a colon.

## Compatibility and rollback

Untouched metadata keeps no map. A read that needs a `HeaderMap` can
borrow a single empty map. The first write to an untouched value
creates its own map. Clones of cached request headers share storage
until a write, and copies of owned headers remain independent. A
received map containing protocol headers alone can look empty to
application code. Those fields still have to survive copying.

The library passed 959 tests. The nine targeted integration suites
passed 232 tests. With the Tonic feature enabled, 36 metadata tests and
five adapter checks passed. The library also built on Rust 1.85.

The [tests](../../../pbrs-grpc/src/metadata.rs) check copy-on-write,
wire sensitivity, repeated and combined binary values, retry counts,
and ASCII case handling including punctuation. The [peer report](interop.json)
lists each case and direction. All 11 combinations passed
`custom_metadata`. The whole run passed 164 cases, with no failures or
retries. Unsupported cases remain open.

| Endpoints and transport | Passed | Unsupported |
| --- | ---: | ---: |
| Native and both directions with grpc-go `dd51b1c90aaf`, plaintext | 46 | 8 |
| Same, TLS | 46 | 8 |
| Native, mutual TLS | 18 | 0 |
| Tonic 0.14.6 in both directions, with and without the pbrs adapter, plaintext | 54 | 18 |

Revert if a copied value changes another request or exposes a reserved
header. For the local performance check, require at least 2% fewer
instructions or allocations on the targeted constructors and clone,
with no control losing over 1% on either measure. Recheck endpoint
CPU, p99 and allocations separately before changing the Tonic tables.

## Replay

From the repository root, read the archived samples with Python 3.10+
or run a fresh local comparison on Linux with Git history, the locked
Rust dependencies, `protoc` and Valgrind. Choose two available CPUs or omit `CHECK_CPU`
for a single run.

```sh
python3 -B docs/evidence/grpc-empty-metadata/timing.py docs/evidence/grpc-empty-metadata/cpu.json
python3 -B docs/evidence/grpc-empty-metadata/timing.py docs/evidence/grpc-empty-metadata/placement.json
CPU=2 CHECK_CPU=3 bash docs/evidence/grpc-empty-metadata/run.sh
```

[run.sh](run.sh) exports the pinned base to a fresh directory and
replaces only the metadata source for the second build. It borrows
the [existing counter and CPU clock](../../../tests/proof/codec_benchmark/src/main.rs)
for both. No tracked manifest or lockfile changes.

```sh
cargo +1.85.0 check --locked -p pbrs-grpc --lib
cargo test --locked -p pbrs-grpc --lib
cargo test --locked -p pbrs-grpc --lib --features tonic metadata::tests
cargo test --locked -p pbrs-grpc --features tonic --test tonic_behavior --test tonic_server
cargo test --locked -p pbrs-grpc --doc metadata::Metadata
cargo test --locked -p pbrs-grpc --test regress_metadata --test endpoint_origin \
  --test rpc --test gaps --test hostile --test message_size --test binlog \
  --test streaming_final_status --test interop_assertions
bash scripts/grpc-interop.sh
bash scripts/grpc-interop.sh --use-tls
bash scripts/grpc-interop.sh --self-only --use-mtls
bash scripts/grpc-interop-tonic.sh
```
