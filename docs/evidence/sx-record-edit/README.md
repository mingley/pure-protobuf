# Editing packed uint32 fields in SX Large

**PK-33b · local dev-loop · December 15, 2026 · [Before](https://github.com/mingley/pure-protobuf/commit/1836d39ebed2a26d274c64f9ba2e1d699ac9fda9) · [After](https://github.com/mingley/pure-protobuf/commit/26dd77a42a4de5b0948c677bca6f173457ec37a3)**

Read all the counts, append 99 to each record, then write the message.
The first write after the edit now uses **1,014 allocation requests,
down 49% from 1,985**. The whole operation, including parsing a slice, uses
**6,444 instead of 7,415**. Prost 0.14.6 still uses fewer requests.

| Requests per message | Before | After | Prost |
| --- | ---: | ---: | ---: |
| Parse copied input | 4,005 | 4,005 | 3,812 |
| Read every count | 1,025 | 1,025 | 0 |
| Append to each record | 400 | 400 | 400 |
| Write with empty output | 1,985 | 1,014 | 14 |
| Full edit with copied input | 7,415 | 6,444 | 4,226 |
| Full edit with shared input | 7,413 | 6,442 | 4,225 |
| Write edited message again | 14 | 14 | 14 |

The [standard SX benchmark](#standard-sx-codec-cases) reuses an
unchanged message and a cleared output buffer. It never performs
this edit. [Full costs and timing](measurements.md) · [Replay](#reproduce)

## Where the savings come from

The 1,000 records each contain four to eight unsigned counts below
1,000. Once we append 99 to every record, 87 packed fields fit in eight bytes,
855 need 9–16 bytes and 58 need 17. Previously 913 vectors grew
past eight bytes and 58 grew again. That accounts for **971 requests**
and **8,232 bytes** in intermediate buffers. Requested bytes include
reallocations, so this difference measures allocator traffic.

The [writer](../../../src/packed.rs) now checks at most eight values
when starting an empty byte vector. Every value needs at least one
byte and every value of 128 or more needs another. If that lower
bound exceeds eight, it reserves the next power of two. Longer or
wider fields can still grow. The initial eight-byte capacity and
subsequent doublings of the scalar writer on the tested toolchains
bound the reservation. Existing capacity skips the check.

In the [before](base.svg) and [after](trial.svg) Callgrind profiles,
`prepare_32bit_bytes` fell from 49.7% to 46.0% of the edited write.
Total instructions for that write fell 5.5% with copied input and
6.1% with shared input. For a full edit the reductions were 1.2% and
1.7%. [Forwarding an untouched message](../sx-record-forward/README.md)
retained the same instruction and allocation counts in this comparison.

An [earlier version](first.json) reserved even when eight bytes
sufficed. It added 1.08% instructions on the short single-byte
control, over the 1% limit. Skipping that reservation kept the
increase to 0.44%. [Splitting off four values](second.json) gave the
same counts as [the simpler bounded loop](trial.json) in all 23 cases.
Prefilled unsigned output added 0.08% instructions. No control
requested more allocations or bytes.

## Timing the full edit

The paired CPU time for a full edit fell in 8 of 12 blocks with
copied input and 10 of 12 with shared input. Median paired reductions
were 3.8% and 7.2% for copied input on CPUs 2 and 1 respectively,
and 8.0% and 2.2% for shared input. Comparing the medians in the
[full tables](measurements.md) can give a different percentage.

| Input | p50 before → after | Prost p50 | p99 before → after | Prost p99 |
| --- | ---: | ---: | ---: | ---: |
| Slice, CPU 2 | 478 → 468 µs | 411 µs | 1.34 → 0.77 ms | 1.47 ms |
| Slice, CPU 1 | 498 → 474 µs | 403 µs | 1.60 → 0.98 ms | 1.25 ms |
| Shared, CPU 2 | 476 → 443 µs | 405 µs | 1.66 → 1.24 ms | 1.61 ms |
| Shared, CPU 1 | 446 → 445 µs | 409 µs | 1.98 → 1.11 ms | 1.63 ms |

Prost led all four p50 comparisons. pbrs had lower p99 in these
samples. With 201 samples per block on a shared VM, the tail can
turn on a handful of observations.

**Regressions to investigate.** Paired CPU for just the edited
write on copied input fell 2.7% on CPU 2 and rose 2.1% on CPU 1.
The mixed-width edit used 7.3% and 2.5% more CPU. The prefilled
unsigned control used 6.1% and 12.4% more. Repeating a write of an
untouched shared message increased from 29.7 to 31.3 µs and 28.6
to 31.6 µs at p50, with 18.2% and 17.0% more paired CPU. Those
cached writes bypass the changed code and had identical instruction
and allocation counts. Repeat the cached controls across independent
builds on an isolated host before attributing a cause.

## Standard SX codec cases

pbrs led Prost 0.14.6 in **9 of 10 medians** when pbrs ran first
and **10 of 10** when Prost ran first. Across both orders, pbrs
won 58 of 60 repeats. The two losses were both `Small` decode.
`Large` encode came close to 3× in both orders. Only `Numbers`
exceeded it. The standard decoder can defer materializing packed
values and the encoder can reuse cached bytes. [Reading every value](../sx-record-counts/README.md)
and [writing to fresh output](../sx-record-forward/README.md)
exercise different paths.

These local results compare two Rust codecs with reconstructed inputs.
The edit optimization cannot explain the standard rankings. A direct
checkout of [SX at `a120d8b`](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
and the [remaining peers and RPC cases](../../gap-audit.md#sx-benchmark-coverage)
are still needed to rank pbrs on that board.

### pbrs first

[Three runs per operation](sx-codec.jsonl) on CPU 0. Ratios above one favor pbrs.

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 82.37 | prost | 81.51 | 0.99× | 1/3 |
| small | encode | 15.43 | prost | 25.69 | 1.66× | 3/3 |
| nested | decode | 639.73 | prost | 760.29 | 1.19× | 3/3 |
| nested | encode | 158.25 | prost | 376.65 | 2.38× | 3/3 |
| numbers | decode | 383.90 | prost | 3,365.55 | 8.77× | 3/3 |
| numbers | encode | 65.02 | prost | 4,315.26 | 66.37× | 3/3 |
| strings | decode | 4,794.96 | prost | 5,094.56 | 1.06× | 3/3 |
| strings | encode | 556.82 | prost | 777.05 | 1.40× | 3/3 |
| large | decode | 261,629.66 | prost | 290,275.45 | 1.11× | 3/3 |
| large | encode | 28,776.11 | prost | 85,394.68 | 2.97× | 3/3 |

### Prost first

[Three more runs per operation](prost-first.jsonl) with reversed driver order.

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 75.39 | prost | 79.30 | 1.05× | 3/3 |
| small | encode | 15.29 | prost | 25.50 | 1.67× | 3/3 |
| nested | decode | 661.72 | prost | 733.46 | 1.11× | 3/3 |
| nested | encode | 159.40 | prost | 368.06 | 2.31× | 3/3 |
| numbers | decode | 358.64 | prost | 3,248.90 | 9.06× | 3/3 |
| numbers | encode | 61.03 | prost | 4,193.87 | 68.72× | 3/3 |
| strings | decode | 4,598.49 | prost | 4,934.76 | 1.07× | 3/3 |
| strings | encode | 536.77 | prost | 746.76 | 1.39× | 3/3 |
| large | decode | 253,417.79 | prost | 274,111.53 | 1.08× | 3/3 |
| large | encode | 27,375.88 | prost | 80,845.45 | 2.95× | 3/3 |

## Compatibility and next steps

The [v35.1 conformance runner](conformance.json) passed two required
runs and one recommended run on `26dd77a` through Edition 2023.
Each passed 5,631 binary and JSON cases and 909 text cases with
zero skips. The [wire tests](../../../src/packed/wire_tests.rs)
cover wide and nonminimal input, cache invalidation and clone
independence. [Storage tests](../../../tests/repeated_storage.rs)
check byte output, allocation requests, requested bytes and final
capacity against scalar writes across width boundaries and reuse.

The 375 library, runtime and storage tests passed on Rust 1.85 and
1.100. So did 35 minimal-feature storage tests, 13 compatibility
tests including the live isolated consumer, and the bare-metal
`alloc-only` build on 1.100. A default-feature patch API comparison
with `1836d39` using cargo-semver-checks 0.50.0 passed 223 checks
and skipped 31.
The pinned `--rust_out` consumer passed 248 tests in 19 upstream
suites and one local suite, with seven documented exclusions.

Across the three 256-item [baseline](base-guard.json) and
[trial](trial-guard.json) decode controls, allocation counts,
requested bytes and syscall counts matched. Instruction counts
varied by less than 0.01%.

PK-33c should test whether the existing field storage can cache
short edited bytes without a separate allocation for every record.
That accounts for 1,000 of the 2,218 extra requests compared with
Prost. [Reading the counts](../sx-record-counts/README.md) accounts
for another 1,025 and parsing for 193. [Earlier experiments](../packed-small-storage-20261213/README.md)
saved input allocations but slowed other reads. Keep those controls
alongside first and repeated writes.

## Reproduce

The [fixture notes](../sx-codec/README.md#reproduce-and-interpret)
explain the reconstructed inputs, the pinned upstream sources and the
lack of independent verification against a direct checkout. Compare
the hashes with direct upstream inputs before submitting any result.

To replay the saved data from the pure-protobuf root, use shell utilities
and Python. [prepare.sh](prepare.sh) reuses the [PK-33 helpers](../sx-record-counts/README.md)
with the new operation list, the same allocator and the same sample windows.

```sh
set -euo pipefail
study="$PWD/docs/evidence/sx-record-edit"
work=$(mktemp -d)
bash "$study/prepare.sh" "$work"
python3 -B "$work/report.py" "$study"
python3 -B "$work/report.py" "$study" --times cpu1.jsonl
python3 -B bench/sx/report.py "$study/sx-codec.jsonl"
python3 -B bench/sx/report.py "$study/prost-first.jsonl"
```

For a fresh comparison, follow the [SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
to set `SX_GRPC_DIR` and build `$GRPC_BENCH_ROOT/bin/codec-prost`.
Continue in the same shell from the repository root. We used a Linux AMD EPYC
9V74 VM, a four-CPU quota, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.
Choose two available CPUs for the custom comparison. SX pins its drivers
to CPU 0. Let all builds and profiles finish before collecting timings.
The [binary hashes](hashes.txt) identify the local builds.

```sh
export CARGO_TARGET_DIR="$work/target"
mkdir -p "$work/public/bin"
cp "$GRPC_BENCH_ROOT/bin/codec-prost" "$work/public/bin/"
for role in base trial; do
  rev=1836d39ebed2a26d274c64f9ba2e1d699ac9fda9
  if [ "$role" = trial ]; then rev=26dd77a42a4de5b0948c677bca6f173457ec37a3; fi
  git worktree add --detach "$work/src-$role" "$rev"
  (
    cd "$work/src-$role"
    mkdir "$work/$role"
    cargo build --locked --release --manifest-path bench/sx/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$work/$role/"
    "$work/$role/codec-pbrs" "$SX_GRPC_DIR/codec/data" --check
    bash "$work/build.sh" "$work/$role"
  )
done
(
  cd "$work"
  for role in base trial; do
    python3 -B measure.py profile "$role" pbrs
    python3 -B flame.py "$role/pbrs-write.cg"
    cp "$role/pbrs.json" "$role.json"
  done
  python3 -B measure.py profile base prost
  cp base/prost.json prost.json
  taskset -c 2 python3 -B measure.py pair base trial times.jsonl
  taskset -c 1 python3 -B measure.py pair base trial cpu1.jsonl
  python3 -B report.py .
  python3 -B report.py . --times cpu1.jsonl
  cp trial/codec-pbrs public/bin/
  export GRPC_BENCH_ROOT="$work/public"
  DRIVERS="codec-pbrs codec-prost" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/sx-codec.jsonl"
  DRIVERS="codec-prost codec-pbrs" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/prost-first.jsonl"
)
python3 -B bench/sx/report.py "$work/sx-codec.jsonl"
python3 -B bench/sx/report.py "$work/prost-first.jsonl"
```

Use the same worktrees to check the three decode controls. Run the
[correctness checks](../sx-record-counts/README.md#correctness-and-regression-checks)
in `"$work/src-trial"` before removing it.

```sh
cells=codec.pbrs.packed_256_owned_decode,codec.pbrs.packed_256_parse_touch,codec.pbrs.unpacked_256_owned_decode
(
  cd "$work/src-base"
  ./scripts/devloop.sh --iters 300 --repeats 3 --cells "$cells" --out "$work/base-guard.json"
  cd "$work/src-trial"
  ./scripts/devloop.sh --iters 300 --repeats 3 --cells "$cells" \
      --baseline "$work/base-guard.json" --out "$work/trial-guard.json"
)
```

The [regression test](../../../tests/repeated_storage.rs)
is `packed_uint32_reservation_matches_scalar_growth_across_edits`.
Revert on any wire or capacity mismatch, or if allocation requests or
instructions regress more than 1% on a primary control. Recheck timings on
dedicated hardware before making performance claims.

Clean up the temporary checkouts after testing.

```sh
git worktree remove "$work/src-base"
git worktree remove "$work/src-trial"
```
