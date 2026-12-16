# Reuse the standard POST headers on repeated calls

**CL-09e · December 16, 2026.** Changing only the native client reduced
its measured instruction count by **2.1–5.8%** in five local profiles.
The first request keeps its four headers even if it must wait for
capacity. Once it seeds the existing cache, an eligible call to the same
method, authority and scheme can skip rebuilding the request.

The comparison holds the Tonic 0.14.6 server and Prost 0.14.4 codec
fixed. [Baseline `5dda141`](https://github.com/mingley/pure-protobuf/commit/5dda141618931513edd161b4017a2841d847e750)
and [the client change](cache.patch.gz) use identical builds apart from
one Rust source file. [Production commit `e497ac1`](https://github.com/mingley/pure-protobuf/commit/e497ac1505e3ad8c6f4144bc4d810a79c7d2b40a)
also includes [the public wire test](../../../pbrs-grpc/tests/endpoint_origin.rs).
The benchmark isolates the client patch from the packed field update.

## Client cost per successful RPC

| Workload | Instructions before → after | Allocation requests | Requested bytes |
| --- | ---: | ---: | ---: |
| Unary, 1 in flight | 27,649 → 26,403 | 8.00 → 8.01 | 9,652 → 9,654 |
| Unary, 8 | 27,463 → 25,882 | 13.43 → 12.03 | 11,342 → 11,187 |
| Four replies, 8 | 34,062 → 32,836 | 20.50 → 19.04 | 14,035 → 14,411 |
| TLS unary, 8 | 35,908 → 35,141 | 15.53 → 14.04 | 15,105 → 14,758 |
| Unary, 16 connections, 128 total | 27,675 → 26,552 | 12.45 → 11.92 | 10,699 → 10,588 |

[Callgrind](instructions.json.gz) and [DHAT](heap.json.gz) ran separately
on the client. Subtract the process total for 128 calls from the total
for 1,024 calls and divide by 896 to reduce startup bias. These are
estimates from two counts per configuration. They include application
and runtime work. The archives store totals and profile digests.
In serial calls the original client could reuse its map. At eight unary
calls in flight, the marginal map clones identified by the profiler
went from 1.45 allocation requests per call to zero. The HTTP/2 frame
still needs storage.

## Limits and controls

The first [timing run](timing.json.gz) used four alternating pairs of
8,192 calls per workload. Every call succeeded. With eight plaintext
unary calls in flight, paired throughput ratios ranged from 0.78 to
2.22×, and the median rate ratio was 0.97×. Tail latency varied in
both directions. Treat the profile results as evidence of work removed.
They do not establish an end-to-end speedup.

The [second timing run](separate.json.gz) pins the server to CPU 0
and the client to CPU 2. The same baseline ran twice per block, with
all six orders of the two baselines and the new client. Each cell ran
4,096 calls. Compare the new build with the mean of the two baselines
in each block. Ratios above one favor the change. Columns show medians
of the six ratios and the absolute variation between identical builds.

| Case | Throughput ratio | Baseline variation | p99 ratio | Baseline variation |
| --- | ---: | ---: | ---: | ---: |
| Serial | 0.99× | 21% | 0.87× | 25% |
| Unary | 1.03× | 7% | 1.09× | 9% |
| Four replies | 1.02× | 8% | 1.10× | 15% |
| TLS | 0.91× | 7% | 0.75× | 9% |
| Pool | 1.11× | 28% | 1.13× | 28% |

A [longer follow-up](../cl-09f/README.md) varied all four client
positions and added warmups. TLS is an open timing concern. Two blocks favored the change for
both measures and four favored the original client. A preliminary
split run overlapped a report replay at startup and was excluded.
Repeat on a quieter host at matched offered load and report p99
and errors before drawing conclusions about throughput. Both timing
passes record client lifetime CPU from the terminal process ticks.
The client and server had separate processes and clocks.

A [longer heap check](long-heap.json.gz) used four pairs of 2,048 calls
on shared CPUs, with the two client orders balanced. Whole-process
allocation requests per RPC, including startup, fell in all 12 pairs.
Unary went from 14.33 to 12.82, four replies from 21.39 to 19.90 and the
pool from 14.26 to 13.58. Four-reply requested bytes varied in both
directions, from 1,175 fewer to 283 more per RPC. Do not infer a memory
footprint reduction from allocation counts alone.

The cache holds one eligible method and origin per process. A different
scheme, authority, path, query or extra metadata must not reuse the
wrong request. Admission still checks capacity and cancellation.
The regression test exercises header ownership through an independent
HTTP/2 peer. Run it in isolation to begin with empty process caches.

## Replay

Use Python 3.12 at the repository root. Replaying recorded samples does
not run a compiler or start any servers.

```sh
d=docs/evidence/cl-09e
python3 -B "$d/compare.py"
python3 -B "$d/recheck.py"
python3 -B "$d/test_compare.py"
cargo test --locked -p pbrs-grpc --test endpoint_origin warm_stock_posts_keep_method_authority_and_metadata_separate -- --exact
cargo test --locked -p pbrs-grpc --lib cache_caller_validates_text_after_input_address_reuse
```

For fresh samples, use Linux x86-64, Rust 1.100.0, protoc 35.1, Valgrind 3.24
and a populated Cargo cache. Local measurements used an AMD EPYC 9V74
and CPUs 0–3. The same original Tonic server executable handled both
clients. Use two Tokio workers per process, one plaintext connection
unless marked, 1,024 bytes in each direction per message, zero payloads
and length checks. These are closed-loop tests with no injected delay.
The [endpoint tables](../grpc-endpoints-20261216/README.md) remain separate.

```sh
set -eu
out=$(mktemp -d)
d=$PWD/docs/evidence/cl-09e
mkdir "$out/src"
git archive 5dda141618931513edd161b4017a2841d847e750 | tar -x -C "$out/src"
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1
for arm in before after; do
  if [ "$arm" = after ]; then (cd "$out/src" && gzip -dc "$d/cache.patch.gz" | git apply -); fi
  cargo +1.100.0 build --locked --offline --release --manifest-path "$out/src/rpc-bench/Cargo.toml" --no-default-features
  cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
for script in compare recheck; do
  taskset -c 0-3 python3 -B "$d/$script.py" --capture "$out/before" "$out/after" --source "$out/src" --dir "$out"
done
```

## Compatibility of the combined changes

[`9c7aac7`](https://github.com/mingley/pure-protobuf/commit/9c7aac7e73a4ec1293f089a9eb5e0126dd9d8d27)
includes both the request cache and the [packed field change](../packed-push-20261216/README.md).
The [conformance record](conformance.json) covers Google v35.1 through
Edition 2023. The [interop record](interop.json) lists the peers, directions
and cases, including unsupported operations. See [commands and limitations](../../gap-audit.md#local-compatibility-checks-on-december-16).
