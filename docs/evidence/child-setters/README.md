# Build and replace nested messages

**December 16, 2026 · local comparison** · [Base `c1637bc`](https://github.com/mingley/pure-protobuf/commit/c1637bccf34338f8907bb07937c2f8c1c10655c4) · [New setters `8c5b24b`](https://github.com/mingley/pure-protobuf/commit/8c5b24b9e8fbef8f21f4a599945e01022748b0c5) · [Measured changes](owned.patch) · [Build hashes](hashes.txt)

A regenerated setter installs the supplied child directly and reuses its
existing box on replacement. This avoids publishing a value into an empty
cache. Keeping that operation out of the caller also kept the stack
reservation in the recursive builder at 64 bytes. An [inline trial](inline.patch)
raised it to 152 bytes and took [50 instructions at depth one](inline.json),
up from 46. The [earlier trials](../codec-nested-20261211/README.md) also
slowed this leaf case.

## Owned messages

Median process CPU in ns, including drop. pbrs and Prost 0.14.4 used the
[same schema](../../../proto/codec_cases.proto). The last column is the
median paired change in CPU across the longer recheck. The CPU columns
show medians of eight shorter runs. Prost was faster on every builder.

| Operation | Base | New | Prost | Instructions before → after | Longer CPU change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Build depth 1 | 8.20 | 8.35 | 2.06 | 46 → 46 | −1.42% |
| Build depth 4 | 133.22 | 89.40 | 27.83 | 964 → 673 | −32.68% |
| Build depth 8 | 294.41 | 201.66 | 65.10 | 2,188 → 1,509 | −32.66% |
| Build an envelope | 71.86 | 60.47 | 13.49 | 417 → 310 | −20.39% |
| Parse depth 4 | 76.84 | 75.12 | 58.04 | 1,027 → 1,027 | −1.67% |
| Parse and read depth 4 | 197.14 | 186.62 | 61.12 | 2,354 → 2,354 | −8.51% |
| Merge duplicate children | 92.77 | 92.27 | 26.78 | 1,251 → 1,251 | +0.37% |
| Forward depth 4 | 107.84 | 112.54 | 114.10 | 1,242 → 1,242 | +1.20% |

[Base profile](base.svg) · [New profile](new.svg) · [Baseline counts](base-pbrs.json) · [New counts](new-pbrs.json) · [CPU, elapsed time and allocations](samples.csv) · [24 triplets](triplets.csv)

Only the three builders that create children reduced instructions.
They used less CPU in all 24 longer triplets, which balanced two runs
of the baseline against the new binary in all six orders. Allocation
counts and bytes held steady on all eight workloads. A depth-four tree
still needs three requests for 264 bytes versus three for 48 with Prost.

The early forwarding loss did not repeat. In a [focused check](controls.csv),
each executable ran twice per block. All six orders ran six times, with
600,000 iterations per launch. Median paired CPU changed by −0.30% for
forwarding and −0.80% for duplicate children. Forwarding wall time changed
by +0.02%. The shared host reported throttling in the [short runs](stats.txt),
[longer runs](triplet-stats.txt) and [final check](control-stats.txt).
Treat small differences as unresolved. The parser, gRPC and kernel
benchmarks need separate qualification.

## Compatibility

Upgrade the runtime before regenerating bindings. New lazy child setters
call `LazyMsg::set_owned`. Older generated consumers still use
`LazyMsg::from_owned` and work with the new runtime.

The four [consumer checks](witness.rs) build the prior and current generated
types together. They cover a destructor that panics, replacing shared
wire with and without reading it first, clone isolation, clearing and
the sparse `Rpc.meta` field. Replacing a populated `meta` required one
allocation with frozen bindings and zero after regeneration. The
[storage tests](../../../tests/repeated_storage.rs) cover oneof state
and simultaneous hot and cold replacement in the bundled bindings.

## Reproduce

Run from the repository root. The first command checks the stored data
with Python 3.12. The second needs Linux, Rust 1.100.0, protoc 35.1, Git,
Valgrind 3.24 and an available CPU. Choose a new output directory.

```sh
d=docs/evidence/child-setters
bash "$d/replay.sh"
taskset -c 3 bash "$d/replay.sh" "$(mktemp -d)/nested"
```

The script regenerates the [nested consumer](../codec-nested-20261211/nested.rs)
with the previous and new runtime sources and preserves its correctness
checks. The measurement function stays out of line for Callgrind.
Subtracting the 1,000-iteration count from the 2,000-iteration count
and dividing by 1,100 includes 10% warmup. The two allocation blocks
per variant use separate instrumented binaries. The peer is fixed to
Prost 0.14.4. No per-request p99 measurements were collected.
