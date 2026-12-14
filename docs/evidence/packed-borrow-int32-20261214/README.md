# Writing packed int32 IDs from a borrowed slice

If you parse a Rust slice and forward the message, the writer can
skip building a vector of decoded IDs. The first write of the example
below went from **three allocations to two**. The second write
still allocates only the output. If you already have shared bytes,
the [shared-input path](../../benchmarks.md#forward-a-packed-field)
can avoid even that intermediate buffer. A [repeat write](#next-experiment)
from a shared frame got slower on four CPUs.

**PK-04ba · local dev-loop · December 14, 2026.** We compared
[the base](https://github.com/mingley/pure-protobuf/commit/a77de11dfdb5458ae3e6c65a495e42d880f02078)
with [the writer](https://github.com/mingley/pure-protobuf/commit/312f4151cc44875b85ae14fbd730231a03411986)
and generated Prost 0.14.4. These are in-process Rust bindings
measurements. Direct C and C++ kernels, reflection, gRPC and
production performance require separate tests.

## Try the example

The message contains IDs 1 through 8 and then 128. They occupy ten
payload bytes. The first write used to request 64 bytes for decoded
values, 16 for packed bytes and 12 for the output. The new writer
requests ten for a private copy and 12 for the output. The message
still holds the original range.

From the repository root, use Python to inspect the recorded first
write, parse and forward together, or a forward followed by an edit.

```sh
study=docs/evidence/packed-borrow-int32-20261214
python3 -B "$study/borrow.py" report latefirst9
python3 -B "$study/borrow.py" report lateforward9
python3 -B "$study/borrow.py" report latethenedit9
python3 -B "$study/comparison.py" --all
python3 -B "$study/private.py" report --work
```

## What the writer checks

The [packed writer](../../../src/packed.rs) checks one unread,
validated window of at most 32 bytes. It skips one-byte values
when looking for encodings that must change. A longer value has to
be minimal and survive conversion to a signed 32-bit integer and
back. For example, an unsigned five-byte `0xffffffff` becomes `-1`,
which takes [ten bytes in an int32 field](https://protobuf.dev/programming-guides/encoding/#signed-ints).

For a canonical private window, the writer copies exactly that range
once into the existing encoding cache. Shared windows keep the
existing marker that refers to the retained bytes. Multiple runs,
bytes needing normalization and fields with values already available
use the ordinary encoder. Concurrent writers use the first
encoding published to the cache. An edit invalidates
the cache. Neither the public API nor the field representation changed.

## How much work did this save?

**Borrowed forwarding got faster. Shared repeat writes got slower.**
For the ten-byte example, parsing and forwarding took about three
quarters of the previous time. The first write alone still took
more time than Prost, which already decoded the field during parsing.

We expected to cut encode work (`latefirst9`) and allocations
during forwarding (`lateforward9`) by skipping the decoded vector.
Compare [before](old/work.json.gz) and [after](new/work.json.gz)
with `comparison.py`. Both passed the 2% improvement requirement.

The [old first write](old/latefirst9.svg) spent about 387 instructions
decoding (28%) and 296 encoding (21%) per call. The [new first write](new/latefirst9.svg)
skips those steps and copies ten bytes. Compare the [old forward](old/lateforward9.svg)
with the [new forward](new/lateforward9.svg) to see where parsing still costs time.

These local ratios divide **previous time or Prost time by updated
pbrs time**. Above 1 means the updated writer was faster. Ranges
cover batch CPU and elapsed time on both logical CPUs. The second
pbrs comparison also includes independent links of both versions.

| Input and operation | Instructions before → after | Previous / updated | Repeat | Prost / updated |
| --- | ---: | ---: | ---: | ---: |
| Borrowed first write | 1,389 → 806 | 2.038–2.075 | 2.004–2.161 | 0.820–0.854 |
| Borrowed second write | 264 → 264 | 0.980–0.984 | 0.940–1.003 | 2.023–2.073 |
| Borrowed forward | 2,134 → 1,629 | 1.338–1.346 | 1.304–1.428 | 1.473–1.534 |
| Borrowed forward and sum | 2,207 → 2,123 | 1.003–1.047 | 1.031–1.054 | 1.160–1.206 |
| Borrowed forward and edit | 3,047 → 2,976 | 1.011–1.025 | 0.970–1.059 | 0.988–1.014 |
| Shared first write | 686 → 596 | 1.046–1.056 | 1.040–1.091 | 1.243–1.259 |
| Shared forward | 1,604 → 1,514 | 0.967–0.990 | 0.993–1.024 | 1.250–1.278 |
| Shared second write, nine copies of 127 | 273 → 273 | 0.963–0.973 | 0.951–0.980 | 2.073–2.087 |
| Full borrowed message, separate consumer | 6,061 → 5,469 | 1.120–1.137 | 1.107–1.135 | 1.516–1.529 |

Borrowed forwarding now needs five allocations requesting 382 bytes,
down from six requesting 452. Prost used four requesting 124. The full
borrowed message saved one allocation and 64 bytes. For the full
shared message, the previous / updated ratios were 0.973–0.982 in
the main build and 0.993–1.021 in the separate consumer.

[All 505 work cases](comparison.py) passed the [local work limit](../../../bench/devloop/README.md).
This includes the 470 existing cases and 35 private-input controls
around parsing, cloning, writing, editing and the 32-byte boundary.
Instructions fell at least 2% in 91 cases. Fourteen cases used fewer allocations.
The largest instruction increase was 0.202% on a one-byte shared field.
The limit applies to work counts. We track timing losses separately.

## Where Prost still leads

**None of the 34 timed cases reached 3×.** The update led Prost in 24
cases on both clocks and both CPUs, trailed in eight and split in two.
The base led in 25, trailed in eight and split in one. The four
separately linked controls had two wins and two losses, also zero at 3×.

Each cell below gives batch CPU, batch elapsed, individual p50 and
individual p99 in nanoseconds. The timer alone measured 20 ns at p50
and 50 ns at p99. Small differences in sampled tails are inconclusive.
The borrowed first write still had a much higher p99 than Prost.

| Operation | CPU | Previous pbrs | Updated pbrs | Prost in base | Prost in candidate |
|---|---:|---:|---:|---:|---:|
| Borrowed first write | 4 | 116.6 / 115.6 / 100 / 821 | 56.6 / 55.5 / 70 / 811 | 47.9 / 46.1 / 61 / 151 | 48.1 / 46.2 / 70 / 130 |
| Borrowed first write | 2 | 121.8 / 121.4 / 100 / 831 | 56.8 / 56.5 / 70 / 791 | 48.9 / 48.4 / 70 / 160 | 48.6 / 48.1 / 61 / 130 |
| Borrowed second write | 4 | 22.8 / 21.7 / 40 / 90 | 23.5 / 22.1 / 40 / 81 | 48.0 / 46.0 / 70 / 131 | 47.8 / 46.0 / 70 / 130 |
| Borrowed second write | 2 | 22.1 / 21.8 / 40 / 90 | 22.9 / 22.5 / 40 / 90 | 47.5 / 46.9 / 61 / 140 | 48.5 / 47.9 / 70 / 141 |
| Borrowed forward | 4 | 132.7 / 131.8 / 141 / 251 | 100.5 / 99.7 / 111 / 201 | 150.8 / 149.3 / 161 / 320 | 151.0 / 149.5 / 170 / 321 |
| Borrowed forward | 2 | 132.9 / 132.6 / 150 / 260 | 99.3 / 99.1 / 120 / 201 | 157.4 / 160.3 / 161 / 330 | 156.7 / 156.3 / 161 / 320 |
| Borrowed forward and sum | 4 | 133.8 / 132.9 / 150 / 251 | 136.0 / 134.2 / 141 / 240 | 155.4 / 154.0 / 170 / 281 | 163.0 / 161.5 / 170 / 301 |
| Borrowed forward and sum | 2 | 135.9 / 135.6 / 150 / 251 | 131.5 / 131.3 / 140 / 250 | 157.0 / 156.3 / 170 / 291 | 159.3 / 158.9 / 170 / 310 |
| Borrowed forward and edit | 4 | 206.8 / 205.9 / 220 / 320 | 206.1 / 205.2 / 210 / 311 | 203.8 / 202.4 / 220 / 371 | 208.5 / 206.9 / 220 / 341 |
| Borrowed forward and edit | 2 | 205.5 / 205.3 / 220 / 380 | 201.6 / 201.4 / 211 / 311 | 204.9 / 204.5 / 220 / 340 | 213.1 / 213.3 / 220 / 361 |
| Shared first write | 4 | 39.9 / 38.9 / 60 / 150 | 38.1 / 36.9 / 60 / 140 | 48.1 / 46.3 / 61 / 160 | 48.0 / 46.0 / 70 / 120 |
| Shared first write | 2 | 39.8 / 39.4 / 60 / 130 | 37.5 / 37.1 / 60 / 140 | 48.4 / 47.9 / 70 / 160 | 48.3 / 47.7 / 61 / 130 |
| Shared forward | 4 | 117.8 / 117.0 / 131 / 201 | 115.9 / 115.1 / 130 / 191 | 152.8 / 151.4 / 161 / 321 | 154.4 / 153.0 / 170 / 310 |
| Shared forward | 2 | 119.4 / 119.2 / 131 / 230 | 120.2 / 119.9 / 130 / 191 | 151.2 / 150.9 / 170 / 340 | 153.7 / 153.3 / 171 / 371 |
| Full shared message, forward | 4 | 426.9 / 425.6 / 430 / 590 | 444.5 / 452.9 / 451 / 580 | 500.7 / 499.6 / 531 / 801 | 517.6 / 516.5 / 511 / 701 |
| Full shared message, forward | 2 | 437.6 / 437.3 / 430 / 611 | 435.2 / 434.9 / 441 / 561 | 516.1 / 516.6 / 531 / 671 | 517.0 / 517.4 / 521 / 701 |

## Next experiment

Start with `shareshortagain9`. On a second write from a shared frame,
CPU time grew from 22.44 to 23.09 ns on CPU 4 and 21.46 to 22.37 ns
on CPU 2. Each version used 273 instructions and requested 11 bytes
once. Repeating on [CPUs 1 and 3](additional.json.gz) with the same
binaries confirmed the loss across both links (0.942–0.973×).
The second write with a two-byte final ID and the full-message edit
also lost time on the original pair, with mixed results on CPUs 1 and 3.

```sh
study=docs/evidence/packed-borrow-int32-20261214
python3 -B "$study/borrow.py" report shareshortagain9
python3 -B "$study/repeat.py"
python3 -B "$study/borrow.py" original report fullforward16
```

Compare the warm serialization code and fresh links before changing
the cache again. Then isolate the remaining private copy and the high
first-write p99. Keep subsequent reads and edits in the comparison.
Revert if output or cache behavior changes or a primary work count
regresses by more than 1%.

## Correctness and compatibility

Both [generated parse entry points](../../../tests/repeated_storage.rs)
test canonical integer and enum writes, including unknown enum values.
The [two wire examples](../packed-forward-int32-20261214/examples.py) also round trip through Google
upb and C++ with the expected normalization. The broader
[peer check](../packed-mixed-write-20261214/peers.sh) compares both
input paths with 1,488 Python upb 7.35.1 cases, including 294 expected
parse errors. C++ `protoc` 35.1 cross-checks 872 rows. Successful cases
cover serialized size, output bytes, cloning and editing a copy.

All 13 bundled bindings matched regeneration. [Google conformance](conformance.json)
passed three times through Edition 2023 with 5,631 binary and JSON
cases and 909 text cases per run, with zero skips. [Edition 2024](../../edition-2024.md)
needs its own checks.

The shared Rust runner passed 248 tests across 19 upstream suites
and one local suite with seven documented exclusions. Focused Rust
tests passed on 1.100.0 (400) and 1.85.0 (351). All 32 storage tests
without default features, 25 native [publication cell tests](../../../tests/alloc_cell.rs)
and 13 compatibility tests passed, including the isolated offline
consumer. Clippy, offline Cargo Deny and rustdoc passed. The
`alloc-only` runtime requires a bare-metal target. It compiled for
`thumbv7em-none-eabi`. This run excludes embedded execution, Miri,
fuzzing, human guide testing and release qualification.

For a quick local check, run the generated binding tests from the
repository root. Two allocation assertions failed against the base.
The same cases passed with the updated writer.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_int32_
```

With the [pinned tools](../../RELEASE.md) and Google test sources
available, run the peer and compatibility checks too.

```sh
bash docs/evidence/packed-mixed-write-20261214/peers.sh
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo test --locked --offline -p pbrs --test codegen_compat
```

## How to reproduce the comparison

Use Linux, Rust 1.100.0, Python 3, GNU sed and Valgrind 3.24.0. Run
from the repository root with both Git revisions available. Choose
two permitted CPU IDs on your host. Building and running the full
panel takes several minutes. The saved reports above need only Python.

```bash
study="$PWD/docs/evidence/packed-borrow-int32-20261214"
candidate=312f4151cc44875b85ae14fbd730231a03411986
(
    set -e
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" "$candidate"
        bash "$study/profile.sh" "$build"
        (
            mkdir -p "private/$build"
            cd "private/$build"
            ln -s "../../$build/field.time" .
            ln -s "../../$build/field.alloc" .
            python3 -B "$study/private.py" collect --profile
        )
    done
    python3 -B "$study/private.py" report --results private --work
    python3 -B "$study/borrow.py" controls report --results controls --work
    python3 -B "$study/borrow.py" report --results . --work
    (
        cd original
        python3 -B "$study/borrow.py" original report --results . --work
        python3 -B "$study/borrow.py" original collect --cpus 4 2
        python3 -B "$study/borrow.py" original recheck --cpus 4 2
    )
    python3 -B "$study/borrow.py" collect --cpus 4 2
    python3 -B "$study/borrow.py" recheck --cpus 4 2
    python3 -B "$study/borrow.py" report --results . latefirst9
    mkdir additional
    (cd additional; ln -s ../old ../new .; python3 -B "$study/borrow.py" recheck --cpus 1 3)
)
```

[Build steps](build.sh) pin the generated schema, dependencies and
[caller](../packed-byte-sibling-20261214/consumer.rs). The only
library file replaced in the candidate is `src/packed.rs`. Before
timing, the harness checks sums, cloning, output and edits. Both
implementations validate the input. Both get a borrowed slice or
both get shared bytes. Both write a newly owned vector.

The [first and second writes](../packed-forwarding-20261214/writes.rs.inc)
use distinct messages parsed in advance. Forwarding includes parse,
serialization and drop. The [subsequent read and edit](../packed-forward-int32-20261214/after.rs.inc)
start with a forward, then sum every ID or append 99 and write again.

Each [Callgrind profile](profile.sh) counts only the operation in
`packed_window`. Subtract the 500-iteration count from the 1,000-iteration
count and divide by 500. The counting allocator runs separately.
Requested bytes include reallocations. These measurements do not
cover peak memory, syscalls or all copies.

We used two logical CPUs on one AMD EPYC 9V74. [CPU 4](paired.json.gz)
and [CPU 2](long.json.gz) each ran 16 randomized paired blocks. The
second used four times as many iterations. Ratios use the median
of paired ratios and the faster Prost build per block and clock.
Each tail estimate uses 1,024 calls. The [repeat](recheck.json.gz)
used ten blocks per CPU and two links of each pbrs build.

## Why keep a copy?

The [work rule](../../plan/world-class/README.md) rejects a change
that adds more than 1% instructions, allocation requests or requested
bytes on any primary codec case. The following experiments stopped
early. Their screens use different numbers of cases, so compare
individual operations.

| Experiment | First write | Second write | Why it stopped |
| --- | --- | --- | --- |
| [Borrow the private window](held/direct.patch) | 715 instructions, one allocation | 281 instructions | The second write grew from 264 instructions by 6.44%. A trace placed all 17 extra instructions in serialization. |
| [Store short canonical bytes during parse](held/inline.patch) | 334 instructions, one allocation | 272 instructions | 20 of 36 cases exceeded the limit. Parsing and reading nine IDs took 6.46% more instructions. |
| [Use the same cache initializer for both inputs](held/cache.patch) | 817 instructions, two allocations | 264 instructions | 29 of 137 cases exceeded the limit. Even a one-byte shared payload added 30 instructions. |
| [Separate shared and private initializers](held/marker.patch) | 817 instructions, two allocations | 264 instructions | All 470 standard cases passed. First writes of 33- and 34-byte private payloads added 22 instructions, crossing the limit in two extra cases. |

Run `python3 -B docs/evidence/packed-borrow-int32-20261214/held.py`
to check the recorded failures. To remeasure a discarded version,
use a fresh build directory per patch. These commands make a temporary
Git tree and leave the working tree and index untouched.

```bash
study="$PWD/docs/evidence/packed-borrow-int32-20261214"
name=direct
(
    set -e
    work=$(mktemp -d)
    export GIT_INDEX_FILE="$work/index"
    git read-tree a77de11dfdb5458ae3e6c65a495e42d880f02078
    git apply --cached "$study/held/$name.patch"
    trial=$(git write-tree)
    unset GIT_INDEX_FILE
    cd "$work"
    bash "$study/build.sh" old
    bash "$study/profile.sh" old
    bash "$study/build.sh" new "$trial"
    cd new
    python3 -B "$study/held.py" --measure "$name"
)
```
