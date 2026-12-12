# Appending a batch to a generated repeated field

**PK-32a · dev-loop · December 12, 2026 · A13 and A15.** For
[`repeated int64 ids`](../../../proto/codec_cases.proto), calling
`ids_mut().extend(batch.iter().copied())` on a fresh message used six
allocation requests for 64 values. It now uses two. Prost uses one.
The [guide](../../guides/codegen.md#append-repeated-values) shows when to
append and when to replace.

The [baseline](https://github.com/mingley/pure-protobuf/tree/027d7e35c8d5ca98f003d5e2b68ae3d14fbbab50)
pushed each value separately. The
[change](https://github.com/mingley/pure-protobuf/commit/a26e278584a7648c7475a3539d3267ef969fb0bd)
lets the backing vector use iterator length information and initializes a
fresh packed field with an empty decoded vector directly. Arena writes still
use the element path. Public types, wire format and parsing are unchanged.

## What changed

All numbers are local dev-loop observations. CPU is the median process CPU
time in ns per operation. Requests count allocations and reallocations.
Ir is the estimated instruction count per operation from Callgrind.
Arrows compare pbrs before and after. The control uses Prost 0.14.4.

| Operation | pbrs CPU | Prost CPU | pbrs requests | pbrs Ir |
|---|---:|---:|---:|---:|
| Append 0 | 39.83 → 24.68 | 8.40 | 1 → 1 | 338 → 239 |
| Append 1 | 47.69 → 28.21 | 21.40 | 2 → 2 | 533 → 448 |
| Append 4 | 52.05 → 30.55 | 21.28 | 2 → 2 | 563 → 456 |
| Append 16 | 99.75 → 30.25 | 19.65 | 4 → 2 | 1,429 → 477 |
| Append 64 | 156.38 → 36.54 | 21.84 | 6 → 2 | 2,335 → 561 |
| Append 256 | 350.83 → 87.81 | 67.22 | 8 → 2 | 5,664 → 1,297 |
| Filter then append 64 | 221.53 → 141.89 | 148.41 | 6 → 6 | 3,423 → 2,546 |
| Parse, append 64, encode | 439.57 → 300.46 | 315.60 | 14 → 10 | 6,976 → 4,662 |
| Push 1 | 52.85 → 28.80 | 12.35 | 2 → 2 | 534 → 431 |
| Replace 16 | 52.14 → 52.78 | 8.87 | 3 → 3 | 445 → 445 |
| Parse 16 | 54.78 → 56.05 | 92.42 | 2 → 2 | 592 → 592 |
| Parse 256 | 76.21 → 75.24 | 809.29 | 2 → 2 | 892 → 892 |

- Appending 64 requested 1,096 → 616 B against 512 B for Prost. The
  paired CPU speedup was 3.906–4.429× over prior pbrs and 0.551–0.604×
  against Prost. The same batch after parsing and before encoding used
  2,479 → 1,031 B against 647 B and reached 1.028–1.084× Prost. Neither
  operation meets the 3× target against Prost.
- The filtered case had overlapping CPU results. Parse-only controls
  compare a deferred packed read with eager decoding and cannot establish
  a full-read win. Replace uses the generated setter and Prost collection.
  Its 16-value CPU median rose 1.2% and the small parse median rose 2.3%.
  All three controls had unchanged instructions and allocation counts.
- [Eight longer pairs](repeat.json) alternated the two pbrs builds, using
  750,000 operations per process or 125,000 round trips. The median paired
  speedups were 0.993× for replace, 1.021× and 0.993× for parsing 16 and
  256, 4.214× for append 64 and 1.455× for the round trip. Append and
  round trip improved in all eight pairs. No cgroup throttling was
  recorded during either capture.

## Why the small batches matter

Delegating to `Vec::extend` alone raised the instruction estimates for
zero and one value from 338 and 533 to 343 and 550. A length check made
both worse. Initializing the decoded vector directly removes extra setup
even when the iterator is empty. In the 5,000-operation append-64 profiles,
`RawVec::grow_one` accounted for 49.1% of the
[baseline](base.svg) instructions under the driver. It disappears from
the [new profile](candidate.svg). Inclusive `Packed::force_vec` cost fell
from 1,053,669 to 531,974 instructions. These profiles include warmup and
preflight. The table uses differences between two runs to remove fixed costs.

This comparison clears the local instruction and allocation thresholds
for these cases. Reopen if a repeat shows more than 1% primary instruction
or allocation regression, or if the targeted improvement falls below 2%.
The [storage regression](../../../tests/repeated_storage.rs) originally
saw seven requests for 256 values appended to three. It now checks at most
one, plus no growth with reserved space, existing values, unknown lengths
and cached packed bytes. The library tests cover arena strings.

The remaining cost includes the 104-byte packed state even for empty
mutation. Profile that separately from the boxed vector header for
non-packed fields in [PK-32](../../gap-audit.md#start-the-next-task).
Keep empty, sparse, already populated and parsed messages in the next
comparison. This change does not qualify a storage redesign.

## Replay or reproduce

From a checkout with both revisions available, run the report with Python
3.10+ or repeat the comparison on Linux with Cargo, Git, GNU sed, protoc and
Valgrind. The [build](build.sh) uses the locked codec consumer and its
existing generators, allocator counters and process clock. Both builds use
the same [driver](append.rs). Only the two runtime source files differ.

```sh
repo=$PWD
proof=$repo/docs/evidence/repeated-extend-20261212
python3 -B "$proof/probe.py"
scratch=$(mktemp -d)
(cd "$scratch" && bash "$proof/build.sh" "$repo" base &&
  bash "$proof/build.sh" "$repo" candidate && python3 -B "$proof/probe.py" --run)
```

- Append consumes the same prepared slice of increasing positive i64 values
  with `iter().copied()`. Each operation creates an owned generated message,
  appends the batch, passes the whole result through a black box and drops it.
  Filter retains all values and has no useful lower bound. Round trip parses
  an identical borrowed input containing `[7, -1, 300]`, appends 64 values,
  encodes an owned vector and drops the result. Both implementations check
  all expected values and exact encodings before timing.
- The [report](probe.py) checks all [raw samples](samples.json). Each case
  runs in fresh processes pinned to one CPU with 64 warmups. Process CPU
  uses all six peer orders with 100,000 operations per block or 50,000
  for round trips. The JSON also retains wall time. The Prost control runs
  in the baseline binary. Two instrumented processes count requests and
  requested bytes over 1,024 iterations. Reallocation counts the entire
  new request. Retained and peak memory were outside this comparison.
- Separate uninstrumented binaries run under Callgrind at 1,024 and 2,048
  iterations. The difference divided by 1,024 estimates instructions per
  operation. Startup and output formatting can cause small differences.
  Host settings were Linux on a shared AMD EPYC 9V74, logical CPU 4,
  Rust 1.100.0, thin LTO, one codegen unit, line tables, protoc 35.1,
  Python 3.12.14 and Valgrind 3.24.0. These local comparisons do not
  qualify RPC throughput, latency tails or general codec performance.

Replay the longer pairs with `python3 -B "$proof/repeat.py"`. For a new
capture run `(cd "$scratch" && python3 -B "$proof/repeat.py" --run)`.
To inspect the inclusive profiles, run the following in the same shell.

```sh
(cd "$scratch" && for name in base candidate; do
  valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
    --separate-callers=12 --callgrind-out-file="$name.flame" \
    "./$name.cpu" pbrs append 64 5000
  callgrind_annotate --inclusive=yes "$name.flame"
done)
```

## Local correctness checks

```sh
cargo test --locked -p pbrs --lib --test repeated_storage --test google_shared --test upb_kernel
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
```

The bare-metal check was compile-only. No new unsafe code, codec logic,
generator or transport changes were needed. Full upstream conformance,
Miri, production qualification and dedicated-host measurements remain
outside this run.
