# Forwarding negative packed int32 values

**PK-04at · local dev-loop · December 14, 2026.** Updating the
[runtime](https://github.com/mingley/pure-protobuf/commit/7a6ab33c80405cd5c256d0ce401bb14a537bf812)
saves four reallocations for 16 negative IDs. Existing generated
Rust bindings pick up the change without regeneration. The hypothesis
was that reserving space for the leading negatives would help handlers
that parse a message and send it once. Compare that operation with
writing an already parsed message, where Prost still has an advantage.

Run from the repository root to inspect the saved data without a build.

```sh
study=docs/evidence/packed-negative-int32-20261214
python3 -B "$study/negative.py" report sharenegativefullforward16
python3 -B "$study/negative.py" report sharenegativefullfirst16
python3 -B "$study/negative.py" report sharenegativefullreadedit16
python3 -B "$study/negative.py" stages
python3 -B "$study/negative.py" report --all
python3 -B "$study/negative.py" recheck
```

## Which operation improved?

The table compares CPU time on the [base](https://github.com/mingley/pure-protobuf/commit/562ae6bbb281221d214a0b324d61c5cf86b78cb3)
or Prost 0.14.4 with the new pbrs time. Above 1 favors the new build.
Each pair shows logical CPUs 4 and 2 on one host. Input is shared.
The first four rows use a full message with 16 copies of `-1`.

| Operation | Base / new | Prost / new |
| --- | --- | --- |
| Parse and forward | 1.116 / 1.100 | 1.047 / 1.033 |
| Parse, read IDs, append 99 and write | 1.088 / 1.101 | 1.004 / 1.031 |
| First write after parsing | 1.291 / 0.927 | 0.487 / 0.431 |
| Repeated write of one unmodified message | 1.012 / 1.006 | 4.334 / 4.265 |
| Parse and forward 128 negative IDs only | 1.051 / 1.065 | 1.728 / 1.759 |
| Full message, forward IDs 1 through 16 | 0.978 / 1.002 | 1.233 / 1.240 |
| Full message, forward 16 mixed-width IDs | 1.010 / 0.993 | 0.866 / 0.890 |

**Forwarding improved across both linked consumers.** For the full
negative case the base was at 0.926 / 0.934 of Prost. Both now make
13 requests, although pbrs requests 1,757 bytes vs 694. Paired CPU
ratios for base / new were 1.098–1.119 on the repeat. The first write
alone varied from 0.925 to 1.103 on repeats. The positive control
added eight instructions on the first write and on forwarding.
[Repeating the original consumer](original/recheck.json.gz) gave
0.959–0.993 on borrowed positive forwarding. Do not infer a general
speedup.

| Shared message with 16 negative IDs, p50 / p99 in ns | Before, CPU 4 | After, CPU 4 | Before, CPU 2 | After, CPU 2 |
| --- | ---: | ---: | ---: | ---: |
| Parse and forward | 711 / 871 | 651 / 811 | 711 / 1,553 | 651 / 832 |
| Parse, read, edit and write | 761 / 912 | 681 / 1,462 | 761 / 1,412 | 681 / 871 |
| First write after parsing | 321 / 2,023 | 281 / 1,833 | 321 / 1,943 | 281 / 1,892 |

Editing had a worse p99 on CPU 4. Timer cost was 20 / 40 ns on both
CPUs with zero recorded throttling events.

**8 of 77 cases reached 3× Prost on both clocks and CPUs**, compared
with 6 on the base revision in this run. 29 trailed throughout, down from 31.
The two new crossings were a repeated write and forwarding 128
one-byte IDs. Neither used the negative reservation, so the crossings
are sensitive to the build and measurement. No gRPC, kernel, reflection
or release qualification follows from these codec cases.

## Where do the five requests go?

On a full shared message with 16 copies of `-1`, each negative `int32`
needs ten bytes. Reserving the encoded field once removes four growth
steps. A new `Vec` is still returned for each `serialize()`.

| First write after parsing | Before | After |
| --- | ---: | ---: |
| Decode the IDs | 3 | 3 |
| Encode the packed bytes | 5 | 1 |
| Allocate the result | 1 | 1 |
| Total requested bytes | 640 | 490 |

In the [old](old/sharenegativefullfirst16.svg) and
[new](new/sharenegativefullfirst16.svg) profiles, the encoder fell
from 2,071 to 1,363 instructions per first write. The decoder stayed at
1,851. Total instructions fell 13.70%, from 5,168 to 4,460.
Prost used 3,435 and requested 218 bytes in one allocation. Including
parsing, [forwarding](new/sharenegativefullforward16.svg) took 10.68%
fewer instructions than the [base](old/sharenegativefullforward16.svg)
and requests fell from 17 to 13. Reading the IDs and appending 99
before writing reduced requests from 19 to 14 vs the previous writer.

**Why count signs?** The [writer](../../../src/packed.rs) checks only
fresh buffers starting with a negative value. It checks 32 signs at a
time with a bitwise AND, then locates the first nonnegative value
in the remaining group. An entirely negative run needs exactly
ten bytes per ID. For a mixed run, the writer reserves the space
the existing scalar loop would have needed by the first nonnegative
value. For example, three negatives and a one-byte value grow the
buffer from 10 to 20 to 40 bytes. Starting with 40 avoids two growth
steps. Reserving only 30 could make the next append grow it to 60.

Rounding fits because a valid `i32` slice has at most
`isize::MAX / 4` elements. The writer checks the byte limit before
multiplying by ten. The estimate only affects space. The existing
scalar encoder still sign-extends each negative value. Mixed inputs
may need further growth. The parser, cache, caller-supplied capacity,
public APIs and generated files are unchanged.

## Acceptance and rollback

The [dev-loop rule](../../../bench/devloop/src/main.rs) looks for at
least 2% fewer instructions or allocation requests on the target.
Revert the reservation if any case adds over 1% in instructions,
requests or requested bytes in the same setup, or if canonical bytes
change. Run these commands from the repository root.

```sh
study=docs/evidence/packed-negative-int32-20261214
python3 -B "$study/negative.py" report --work
for group in original boundaries signs bulk; do
    python3 -B "$study/negative.py" "$group" report --work
done
```

Compare [old](old/work.json.gz) and [new](new/work.json.gz).
Four of the 77 cases saved over 2% in both instructions and requests.
The largest instruction increase across the five comparisons was 0.48%
for the first write of 17 one-byte IDs. None exceeded the work limit.
The [short-run comparison](boundaries/new/work.json.gz) includes the
20 late-wide cases from PK-04as. In [42 sign controls](signs/new/work.json.gz)
35 saved allocation requests. All [four large cases](bulk/new/work.json.gz)
saved requests. Forwarding 2,048 negative values took 1.10% fewer
instructions and nine requests vs 20. These controls measure work only.

## Next experiment

**Why do 17 IDs take fewer requests than 16?** In the IDs-only
fixture, the first write of 16 negative values took five requests.
Writing 17 negatives took three requests, as did writing 16
negatives followed by a positive 7. Check `sharenegativefirst16`, `sharenegativefirst17`
and `sharetailfirst17` in the work reports.

The [bulk decoder](../../../src/wire.rs) starts reserving from the
minimum possible count **above 160 bytes**. Sixteen negative values
occupy exactly 160. Test a bounded reservation after confirming a
valid wide prefix. Compare 159, 160 and 161 bytes, overflow in the first
or later value, a truncated tail, caller storage, mixed widths, first
reads and edits. [An earlier speculative count](../packed-initial-20261213/README.md#change-one-byte)
allocated on a malformed first value and slowed other cases. Preserve
that control. Keep the first-write and forwarding comparisons separate
and repeat the edit tails before claiming a latency improvement.

## Reproduce the comparison

Use a checkout with both revisions. This run used Linux x86-64,
an AMD EPYC 9V74, Rust 1.100.0, protoc 35.1, Python 3.12 and
Valgrind 3.24.0. Select two available logical CPUs. Start at the
repository root with the locked dependencies cached.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-negative-int32-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 7a6ab33c80405cd5c256d0ce401bb14a537bf812
        bash "$study/profile.sh" "$build"
        bash "$study/signs.sh" "$build"
        mkdir -p "bulk/$build"
        (
            cd "bulk/$build"
            for exe in field.time field.alloc; do ln -s "../../$build/$exe" "$exe"; done
            python3 -B "$study/negative.py" bulk collect --profile
        )
    done
    for group in original boundaries signs bulk; do
        python3 -B "$study/negative.py" "$group" report --results "$group" --work
    done
    python3 -B "$study/negative.py" report --results . --work
    (
        cd original
        python3 -B "$study/negative.py" original collect --cpus 4 2
        python3 -B "$study/negative.py" original recheck --cpus 4 2
    )
    python3 -B "$study/negative.py" collect --cpus 4 2
    python3 -B "$study/negative.py" recheck --cpus 4 2
    python3 -B "$study/negative.py" report --results . sharenegativefullfirst16
)
```

The [builder](build.sh) reuses the [same generated consumers](../packed-int32-write-20261214/build.sh)
and Cargo lock, changing only `src/packed.rs` on the second build.
The [write loops](../packed-forwarding-20261214/writes.rs.inc) check
canonical bytes before timing. A first write starts after parsing.
Forwarding includes parsing. Both return owned output. The full
fixture includes strings, a map, a nested message and a bytes field.
The [sign controls](signs.rs.inc) use the same first write with only
the IDs set. [Boundary cases](negative.py) include two-byte endings
and runs of 1 through 128 negative IDs at selected lengths.

Each CPU has 16 randomized paired blocks. The second uses four times
the batch length. The reported ratios are medians of paired ratios,
with the faster linked Prost time in each block. Each p50 and p99
uses 1,024 individually timed operations. See the [first CPU](paired.json.gz),
[second CPU](long.json.gz), [relinked binaries](recheck.json.gz)
and [original consumer](original/recheck.json.gz). The latter two
repeat batches in ten blocks per CPU. Instructions use the Callgrind
slope from 500 to 1,000 operations. A separate allocation build counts
requests, including reallocations. Requested bytes do not measure
peak memory or retained input.

## Why the first attempt failed

[Counting one sign at a time](scalar.patch) saved four allocations on
the full 16-ID first write. On [2,048 negative IDs](scalar-bulk.json.gz)
it cost 1.81% more instructions to forward the message. Three
[eight-ID mixed controls](scalar-signs.json.gz) also exceeded the
limit. Those short cases bypassed the new scan. Their allocation
counts were unchanged, so the comparison does not isolate the cause.
The same work limits apply. To replay the failed check, expect a
nonzero exit and three reported regressions.

```sh
study=docs/evidence/packed-negative-int32-20261214
trial=$(mktemp -d)
mkdir "$trial/old" "$trial/new"
cp "$study/bulk/old/work.json.gz" "$trial/old/"
cp "$study/scalar-bulk.json.gz" "$trial/new/work.json.gz"
python3 -B "$study/negative.py" bulk report --work --results "$trial"
```

## Check wire compatibility

Use a clean scratch checkout with the [pinned Google tools](../../../vendor/google/PIN).
[peers.sh](peers.sh) uses Python protobuf 7.35.1 with upb and protoc
35.1. It adds [112 rows](negatives.py.inc) to the
[previous oracle](../packed-int32-write-20261214/peers.py), including
five-byte inputs that narrow to negatives, split runs, nonnegative
insertions and truncated payloads. The [generated Rust check](../packed-int32-write-20261214/peers.rs)
uses borrowed input and shared `Bytes`. It verifies canonical output,
serialized length, an append on a clone and the original after editing.

```sh
bash docs/evidence/packed-negative-int32-20261214/peers.sh
cargo test --locked -p pbrs --test repeated_storage packed_int32_
```

The [regression](../../../tests/repeated_storage.rs) failed on
`562ae6b` with five requests for 310 bytes when writing nine negatives.
It now requests 90 bytes once. The generated test also checks the first
and second writes of borrowed and shared messages.

The consumer matched all 812 upb rows, including 31 malformed rows.
Protoc checked 196 of them. The [conformance summary](conformance.json)
records 5,631 binary and JSON plus 909 text cases per pass on the
clean runtime revision. Both required runs and the recommended run
passed with no skips through Edition 2023. [Edition 2024](../../edition-2024.md)
remains separate. All 13 bundled bindings matched, and the shared
Rust runner passed 248 tests with seven documented exclusions.

Use the [runtime check commands](../packed-int32-write-20261214/README.md#runtime-checks)
from PK-04as on this revision. The focused Rust 1.100.0 suite passed
390 tests, and the Rust 1.85.0 suite passed 341. 22 storage tests
passed without default features. The embedded target was compile-checked.
Formatting, Clippy, Cargo Deny, strict rustdoc and 13 code generation
compatibility tests passed, including the isolated offline consumer.
No fuzzing, Miri, release qualification or human guide testing ran here.
