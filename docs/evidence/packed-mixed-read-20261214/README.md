# Reading eight short IDs followed by 128

**PK-04aw · local dev-loop measurements · December 14, 2026.**
In a packed `int32` field, IDs 1 through 8 take one byte each.
The final ID `128` takes two. The [previous decoder](../packed-short-read-20261214/README.md#next-experiment)
could allocate once for nine one-byte IDs. Adding that continuation
bit sent the whole run through the scalar loop. We tested whether a
short, complete tail lets us skip two growth steps when reading or
forwarding this message.

**What changed for my handler?** With shared input, parsing and
forwarding just this field now takes six allocation requests instead
of eight. The updated runtime used about 27–29% less CPU for that
operation here. Prost still used less CPU and fewer allocations.
You can use the updated runtime with your existing generated code.

## Try the example

Run from the repository root to inspect the saved measurements.
A first write uses an already parsed message. The remaining operations
include parsing. The edit sums the IDs, appends 99 and serializes.

```sh
study=docs/evidence/packed-mixed-read-20261214
python3 -B "$study/mixed.py" report sharelatefirst9
python3 -B "$study/mixed.py" report sharelateread9
python3 -B "$study/mixed.py" report sharelateforward9
python3 -B "$study/mixed.py" report sharelatereadedit9
python3 -B "$study/mixed.py" report sharelatefullforward9
```

## Where did the six requests go?

The [base](https://github.com/mingley/pure-protobuf/commit/4bcc532f64f760a2545ef0aa86522fadf7426006)
and [new runtime](https://github.com/mingley/pure-protobuf/commit/8d0159acc7083354af1f79bd87d52807456a7904)
use the same generated `Rpc32` bindings. On the first write of the
field alone, the [old decoder](old/sharelatefirst9.svg) grew from
four to eight to 16 slots. The [new decoder](new/sharelatefirst9.svg)
starts at 16. The encoder still grows its buffer once to fit ID `128`.

| First write | Base requests | New requests | Base bytes | New bytes |
| --- | ---: | ---: | ---: | ---: |
| Decoded IDs | 3 | 1 | 112 | 64 |
| Packed bytes | 2 | 2 | 24 | 24 |
| Output, including tag and length | 1 | 1 | 12 | 12 |
| Total | 6 | 4 | 148 | 100 |

Prost 0.14.4 used one request for 12 bytes. It has already decoded
the IDs at this point. Include parsing when comparing a handler that
receives a message and forwards it once.

## Why can the decoder reserve 16 slots?

The [short decoder](../../../src/packed.rs) handles fresh storage and
8–15 bytes. If the first eight IDs each occupy one byte, there can
be at most seven bytes left. When the final byte ends a value, that
tail must be complete and is too short to overflow a 64-bit varint.
A mixed run contains at least nine IDs. It fits at most 14 because
at least one ID takes two or more bytes. Scalar pushes would reach
16 slots too.

The ordinary loop still decodes the tail. An unfinished final value
keeps the whole run on that loop, preserving the valid prefix on error.
Eight or more one-byte values with no continuation bits still decode
together. A supplied buffer keeps its original growth behavior.

## How much work did we save?

Unless marked otherwise, the input uses shared bytes and contains
only the packed field. The full message adds the other fields of
`Rpc32`. The instruction estimates include allocator work and are
rounded to the nearest integer.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| First write | 6 → 4 | 148 → 100 | 2,014 → 1,498 | 1 / 12 / 727 |
| Parse and sum | 5 → 3 | 440 → 392 | 2,346 → 1,381 | 3 / 112 / 1,672 |
| Parse and forward | 8 → 6 | 476 → 428 | 3,220 → 2,255 | 4 / 124 / 2,341 |
| Parse, sum, append 99 and write | 8 → 6 | 477 → 429 | 3,372 → 2,407 | 4 / 125 / 2,475 |
| Full message, first write | 6 → 4 | 203 → 155 | 2,678 → 2,159 | 1 / 67 / 1,678 |
| Full message, parse and forward | 14 → 12 | 1,470 → 1,422 | 6,970 → 6,210 | 13 / 543 / 7,319 |
| Seven short IDs then 128, first write | 5 → 5 | 83 → 83 | 1,788 → 1,787 | 1 / 11 / 684 |
| Thirteen short IDs then 128, first write | 5 → 3 | 145 → 97 | 2,040 → 1,521 | 1 / 17 / 954 |
| Fourteen short IDs then 128, first write | 4 → 4 | 202 → 202 | 1,786 → 1,785 | 1 / 18 / 997 |

In the first-write profiles, inclusive instructions per call fell
from about 757 to 387 in the decoder. They also fell from 556 to
410 in the unchanged encoder. The profiles include allocation, so
crediting the whole difference to the decode loop would overstate
its effect. Compare the [read before](old/sharelateread9.svg) and
[after](new/sharelateread9.svg) with [forwarding before](old/sharelateforward9.svg)
and [after](new/sharelateforward9.svg).

## How does it compare with Prost?

**None of these 44 cases reached 3×.** Prost won all ten first writes.
Counting cases where Prost took less CPU and elapsed time on both
runs, the total fell from 39 to 26. This selection focuses on mixed
widths and first writes. The [earlier 161-case panel](../packed-short-read-20261214/README.md#how-does-it-compare-with-prost)
covered different operations. Compare the two builds within this run.

Each pair gives CPU ratios for logical CPUs 4 and 2 on one host.
Values above 1 favor the new runtime. For example, it used about
three quarters of the previous CPU time to forward the nine IDs.
Prost still forwarded that field alone faster. With the full message,
the new runtime led Prost by 1.13–1.16×. The last column shows the
range when we repeated the comparison with two links of each build.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| First write | 1.315 / 1.297 | 0.437 / 0.420 | 1.228–1.317 |
| Parse and sum | 1.665 / 1.554 | 1.036 / 1.020 | 1.473–1.582 |
| Parse and forward | 1.410 / 1.364 | 0.943 / 0.948 | 1.342–1.433 |
| Parse, sum, append 99 and write | 1.391 / 1.369 | 0.931 / 0.905 | 1.298–1.380 |
| First write with borrowed input | 1.283 / 1.257 | 0.408 / 0.395 | 1.166–1.298 |
| Full message, first write | 1.185 / 1.208 | 0.733 / 0.671 | 1.137–1.235 |
| Full message, parse and forward | 1.151 / 1.139 | 1.133 / 1.159 | 1.074–1.148 |
| Nine one-byte IDs, first write | 1.002 / 1.008 | 0.430 / 0.412 | 0.942–1.026 |
| Seven short IDs then 128, first write | 0.998 / 1.024 | 0.348 / 0.339 | 0.965–1.047 |
| Thirteen short IDs then 128, first write | 1.336 / 1.259 | 0.547 / 0.557 | 1.172–1.239 |
| Fourteen short IDs then 128, first write | 1.000 / 1.004 | 0.438 / 0.474 | 1.016–1.053 |
| Five two-byte IDs, first write | 1.035 / 1.021 | 0.294 / 0.291 | 0.956–1.009 |
| Mixed 26-ID edit | 1.031 / 1.064 | 1.019 / 1.033 | 0.998–1.075 |
| Full message, 16 negative IDs, first write | 0.767 / 1.039 | 0.479 / 0.550 | 1.023–1.062 |

The mixed 26-ID edit was slower in the previous experiment. Here the
repeat spans 0.998–1.075× against this run's base, with a one-instruction
difference and the same allocations. Keep it as a control. The first
write of 16 negative IDs in the full message also varied substantially
between runs. Forwarding seven short IDs then `128` slowed down on both
primary runs (0.946× and 0.933×). The repeat ranged from 0.899× to
1.008×. That case still uses the scalar loop. Recheck before treating
a timing shift on that input as a change in work.

## Where did latency get worse?

The first write of the nine IDs took 110 ns at the median, down
from 140 ns. Its p99 **rose** by 40 and 50 ns. Including parsing,
the forwarding p99 fell by 191 and 160 ns. The negative-ID control
also had higher first-write tails. A faster batch does not guarantee a
faster individual call. The clock alone measured 20 ns at the median
and 40 or 31 ns at p99. These samples include that overhead.

| Operation, p50 / p99 in ns | Before, CPU 4 | After, CPU 4 | Before, CPU 2 | After, CPU 2 |
| --- | ---: | ---: | ---: | ---: |
| First write | 140 / 831 | 110 / 871 | 140 / 811 | 110 / 861 |
| Parse and sum | 161 / 380 | 120 / 210 | 170 / 381 | 120 / 210 |
| Parse and forward | 230 / 441 | 170 / 250 | 221 / 440 | 170 / 280 |
| Parse, sum, append 99 and write | 250 / 440 | 181 / 330 | 241 / 431 | 181 / 310 |
| Full message, first write | 171 / 992 | 140 / 931 | 180 / 1092 | 140 / 1052 |
| Full message, parse and forward | 541 / 721 | 471 / 651 | 541 / 701 | 471 / 611 |
| Nine one-byte IDs, first write | 100 / 832 | 100 / 841 | 100 / 862 | 100 / 811 |
| Mixed 26-ID edit | 381 / 501 | 361 / 510 | 390 / 621 | 361 / 491 |
| Full message, 16 negative IDs, first write | 270 / 1723 | 251 / 1813 | 261 / 1722 | 251 / 1863 |

## Recheck the work limits

The [dev-loop rule](../../../bench/devloop/src/main.rs) requires
at least 2% fewer instructions or allocation requests on the target.
Roll back if any pbrs case adds more than 1% in instructions, requests
or requested bytes, or if the decoded values, canonical bytes or
error behavior change.

```sh
study=docs/evidence/packed-mixed-read-20261214
python3 -B "$study/mixed.py" report --work
python3 -B "$study/mixed.py" controls report --work
python3 -B "$study/mixed.py" original report --work
python3 -B "$study/mixed.py" original report sharelargeparse1
python3 -B "$study/mixed.py" report --all
python3 -B "$study/mixed.py" recheck
python3 -B "$study/mixed.py" stages
```

Compared with the [base](old/work.json.gz), the [new build](new/work.json.gz)
saved allocations and at least 2% of instructions in 20 of the 44
timed cases. Nine of the 346 additional controls improved on both
measures ([before](controls/old/work.json.gz), [after](controls/new/work.json.gz)).
The two groups cover all 379 distinct cases from the previous
experiment and 11 new ones. The four separate cases in the original
consumer also passed ([before](original/old/work.json.gz),
[after](original/new/work.json.gz)). None added requests or bytes.
The largest instruction increase was 0.92% for the first write of
nine one-byte IDs, from 1,310 to 1,322. That write still used three
requests for 84 bytes.

Run `original report --all` and `original recheck` to inspect the
four separate controls. In that group two of four remained behind
Prost and none reached 3×. Parsing a 64 KiB message with a single
ID (`sharelargeparse1`) ran about 2% slower on both CPUs. Its repeat
ranged from 0.900× to 1.001× the base. The instruction count remained
1,048 with two requests totaling 328 bytes.

## Next experiment

**Can the encoder skip its second request?** Start with
`python3 -B docs/evidence/packed-mixed-read-20261214/mixed.py report sharelatefirst9`.
In [`encode_i32_prefix`](../../../src/packed.rs), eight one-byte
values fill the initial eight bytes. Appending `128` grows the
buffer to 16. Compare prefixes of 7, 8, 9, 15, 16 and 17 such
values, each followed by `128` or `-1`. Test supplied storage,
split runs, edits, invalid tails and the same reads and writes.

Check a negative suffix before changing the initial reservation.
[`encode_varint_slow`](../../../src/wire.rs) appends all ten bytes
of `-1` together. With this allocator, starting at 16 bytes could
grow to 32 for that suffix, requesting 48 bytes in total. Starting
at eight can grow straight to 18, requesting just 26. Measure both
before deciding. Keep the nine one-byte and 26-ID edit controls
and recheck tails on both links.

These are local generated-binding measurements. Direct upb C and
generated C++, reflection and gRPC transport each need their own
[comparisons](../../gap-audit.md).

## Rebuild the comparison

Use a clean scratch directory on Linux with dependencies cached and
both revisions available. This run used Rust 1.100.0, Python 3.12,
protoc 35.1 and Valgrind 3.24.0 on one AMD EPYC 9V74. Replace 4 and 2
with two logical CPUs available to your process. Start at the
repository root.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-mixed-read-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 8d0159acc7083354af1f79bd87d52807456a7904
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/mixed.py" controls report --results controls --work
    python3 -B "$study/mixed.py" report --results . --work
    (
        cd original
        python3 -B "$study/mixed.py" original report --results . --work
        python3 -B "$study/mixed.py" original collect --cpus 4 2
        python3 -B "$study/mixed.py" original recheck --cpus 4 2
    )
    python3 -B "$study/mixed.py" collect --cpus 4 2
    python3 -B "$study/mixed.py" recheck --cpus 4 2
    python3 -B "$study/mixed.py" report --results . sharelatefirst9
)
```

The [builder](build.sh) reuses the [previous setup](../packed-short-read-20261214/build.sh)
and holds the generated schema, compiler,
`Cargo.lock` and consumer fixed across builds. Only `src/packed.rs`
changes. The [consumer](../packed-byte-sibling-20261214/consumer.rs)
gives both libraries identical input and checks values, bytes,
a clone and an edit. Both writers return fresh, owned output. A
[first write](../packed-forwarding-20261214/writes.rs.inc) uses
a different pre-parsed message each time. A read parses and sums all
IDs. The edit also appends 99 and writes. Forwarding parses and
writes without asking for the IDs.

Each [primary](paired.json.gz) and [longer](long.json.gz) comparison
used 16 randomized paired blocks. CPU 2 ran four times as many
iterations per block. Ratios use the median of paired ratios and
the faster of two linked Prost controls per block and clock. Each
p50 and p99 uses 1,024 individual samples. The [repeat](recheck.json.gz)
used ten blocks per CPU with two links of each pbrs build.
[Instructions](profile.sh) use the difference between 1,000 and
500 Callgrind iterations. The separate allocation build includes
reallocations. Requested bytes are cumulative, so they can exceed
peak memory.

## Check correctness

Run from a clean checkout with the [pinned Google tools](../../../vendor/google/PIN)
and Python protobuf 7.35.1 using upb.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_
cargo test --locked -p pbrs --lib packed_decode
bash docs/evidence/packed-mixed-read-20261214/peers.sh
```

The [regression test](../../../tests/repeated_storage.rs) compares
all 254 continuation patterns in tails of one to seven bytes with
the scalar decoder, including caller storage and the valid prefix
on failure. Both borrowed and shared generated messages previously
needed six requests for the first write of the nine-ID example.

The [reference check](peers.sh) includes [272 additional rows](mixed.py.inc)
covering those tails, complete values split between two field
occurrences and values cut off at the field boundary. The generated
consumer matched all 1,224 upb rows, including 206 expected errors.
C++ `protoc` checked 608 of the rows. The consumer also checks
canonical output, a clone and an independent edit.

The [runtime checks](../packed-int32-write-20261214/README.md#runtime-checks)
matched all 13 bundled bindings. [Google conformance](conformance.json)
passed three times with 5,631 binary and JSON cases and 909 text
cases in each run, with zero skips. The runner covers through
Edition 2023. [Edition 2024](../../edition-2024.md) remains separate.

The shared Rust runner passed 248 tests across 19 upstream suites and
one local suite with seven documented exclusions. The focused Rust
checks passed on 1.100.0 (395) and 1.85.0 (346). All 27 storage tests
without default features and 13 compatibility tests passed, including
the isolated offline consumer. Clippy, Cargo Deny, rustdoc and the
embedded `alloc-only` compile check passed. This run excludes embedded
execution, Miri, fuzzing, human guide testing and release qualification.
