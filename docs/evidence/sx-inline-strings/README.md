# Parsing short children from a shared input

**PK-33q · December 16, 2026 · local experiment.** With regenerated
Rust bindings, parsing SX `Nested` and reading every field from shared
input took **671 ns** at p50, down from **861.5 ns**. Prost took
**691 ns**. All six p50 pairs favored pbrs. None reached 2×.

[Base `07998ad`](https://github.com/mingley/pure-protobuf/tree/07998ad9189f249d41fb284111f272834686ad74) ·
[Generator `f85ece5`](https://github.com/mingley/pure-protobuf/commit/f85ece5f82dd6b1b2a0d1b92e7ff75f238510646) ·
[Paired times](times.jsonl) · [Standard SX scores](../../benchmarks/README.md#sx-workloads)

## Where it helps

Median p50 / p99 in ns per operation, across the six orders of the
three binaries. A read visits every field. Forwarding writes the
unchanged message. An edit reads, modifies and writes it.

| SX Nested | Previous pbrs | Revised pbrs | Prost 0.14.6 | pbrs instruction change |
| --- | ---: | ---: | ---: | ---: |
| Shared parse and drop | 816.5 / 1,127 | 631 / 961 | 656 / 1,006 | −7.12% |
| Shared parse and read | 861.5 / 1,221.5 | 671 / 936 | 691 / 976.5 | −6.59% |
| Shared forward | 1,062 / 1,572 | 881 / 1,502.5 | 1,021 / 1,762.5 | −5.04% |
| Shared edit | 1,131 / 1,542 | 951 / 1,492 | 1,076.5 / 1,833 | −4.68% |
| Slice parse and drop | 616 / 661 | 616 / 826 | 620 / 911 | 0% |
| Slice parse and read | 651 / 886 | 656 / 991.5 | 641 / 1,102 | 0% |

The standard SX decode uses a slice and drops the result. Its
[separate driver](../../../bench/sx/README.md#compare-the-rust-codecs)
uses timed batches. These full reads measure a different operation.
Prost still used fewer allocations on shared full reads of Nested
(13 requests and 664 bytes vs 15 and 2,104) and had lower shared
full-read p50 on Large (275.5 vs 286.4 µs).

## Why the generator can skip a view

Every string has at least a one-byte tag and a one-byte length.
A child of at most 25 bytes can only contain strings that fit the
existing 23-byte inline representation. The generator recognizes
same-file, eagerly decoded children with singular strings and scalars
and optionally one more level of scalar-only messages. It checks the
resolved descriptor. Unknown fields already copy from the slice.
Longer children retain their normal sharing policy. Lazy or boxed-only
profiles, cold storage, bytes, maps, extension ranges and external
parsers keep their previous behavior. Regenerate with
`owned_message_fields(true)` to use this path.

The [original](nested-base.svg) and [new](nested-trial.svg) profiles
show the change. Ten temporary input views per Nested disappeared.
Across eight shared reads, the calls took [4,640 instructions](base-windows.jsonl)
before and [zero](trial-windows.jsonl) after. Total instructions per
read fell from 11,295.75 to 10,551.75. The [base](base.jsonl),
[revision](trial.jsonl) and [Prost](prost.jsonl) profiles cover 64
operations and 16 retention checks. pbrs heap traffic and retention
matched throughout. Instructions fell in 32 and matched in 32.

## Controls

The generated helper keeps the length test out of the slice path.
An earlier inline check slowed sparse slice forwarding at p50 by 1.61%
in two 12-block checks. With the helper, the six-order screen still
showed +1.60%. The [first](first/repeat.jsonl) and [second](second/repeat.jsonl)
12-block rechecks showed 0% and +0.80%. Longer runs with
50,001 samples per process on [CPU 1](cpu1/repeat.jsonl) and
[CPU 2](cpu2/repeat.jsonl) showed +0.08% and 0%. An extra copy of
the base moved +0.08% on both. Slice tails varied across runs, including
the higher slice-drop p99 above. Its paired change was 0% and −1.25%
in the rechecks.

Shared full reads used less CPU in all 48 recheck blocks. The median
paired CPU reductions were 16.75%, 17.87%, 18.92% and 17.53%.
Each block shuffled two identical baseline processes and one revised
process. Each entry records process CPU ns, wall p50 and p99 ns,
operations per sample and sample count. The rechecks include the
target and every consistent timing loss from the screen. Revisit if
the instruction gain falls below 2%, another case adds over 1%
instructions, memory grows or a timing regression repeats.

## Replay

One shared Linux x86-64 AMD EPYC 9V74 host, Rust 1.100.0,
protoc 35.1, Valgrind 3.24.0. The cgroup throttle count stayed at
13,256 across the [start](pre), [screen](post), [rechecks](final)
and [longer runs](extended). Both cores belong to the same host.
The [reconstructed inputs](../sx-codec/README.md#reproduce-and-interpret)
matched all five pinned hashes. An authentic SX checkout, all peers
and independent hosts remain open.

From the repository root, replay the checked-in results with Python.
For new samples set `SX_GRPC_DIR` using the
[SX instructions](../../../bench/sx/README.md#compare-the-rust-codecs)
and reserve two logical CPUs. The [driver](reproduce.sh) runs each
timing phase sequentially.

```sh
d=docs/evidence/sx-inline-strings
python3 -B "$d/check.py"
python3 -B "$d/sparse.py"
work=$(mktemp -d)
cargo fetch --locked --manifest-path bench/sx/Cargo.toml
bash "$d/reproduce.sh" "$work/run" 2 1
cargo test --locked --release --manifest-path bench/sx/Cargo.toml
bash docs/evidence/sx-child-windows/consumer.sh "$work/consumer"
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test depth --test typed --test fuzz_parse --test codegen_compat --test upb_kernel
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
```

## Compatibility

The [clean v35.1 run](conformance.json) passed 5,631 binary/JSON
and 909 text cases in each of two required passes and one recommended
pass. This runner stops at Edition 2023. The 464 core and generated
tests, three SX tests, six consumer profiles and 13 bundled binding
checks passed. The Google shared suite passed its 248 tests with
seven documented exclusions. No Google kernel, transport or release
qualification is inferred from these generated-code measurements.
