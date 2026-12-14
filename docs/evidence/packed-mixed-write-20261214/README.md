# Writing eight short IDs and a wider ID into one packed buffer

**PK-04ax · local dev-loop measurements · December 14, 2026.**

Suppose you receive IDs 1 through 8 followed by 128. Those first
eight IDs occupy eight bytes. Writing 128 needs two more. Previously,
the packed writer requested eight bytes and then grew the buffer to
16. The [updated runtime](https://github.com/mingley/pure-protobuf/commit/d9b3da13490a5c32a7aac63b87f6af4c084ba947)
can request 16 once. Existing generated bindings pick this up when
you update `pbrs`.

**For a handler that forwards the message once**, the nine-ID
example used five allocation requests instead of six, including
parsing. The new code used about 6% less CPU on both primary runs.
Prost still led on that field alone. Adding one more short ID before
`128` made the first write slower than the previous runtime.

## Try it on the saved results

From the repository root, compare `128`, `i32::MAX` and `-1` after
the same eight IDs. The last two commands include parsing. Use the
last one to try the full message with strings, a map, metadata and
a bytes field. These reports need only Python.

```sh
study=docs/evidence/packed-mixed-write-20261214
python3 -B "$study/suffix.py" report sharelatefirst9
python3 -B "$study/suffix.py" report sharelastmaxfirst9
python3 -B "$study/suffix.py" report sharelastnegfirst9
python3 -B "$study/suffix.py" report sharelateforward9
python3 -B "$study/suffix.py" report sharelatefullforward9
```

## What happens on the first write?

The [previous study](../packed-mixed-read-20261214/README.md#next-experiment)
found that two of four allocation requests came from the packed
encoder. We tested whether sizing the buffer through the first wider
value could eliminate a growth step without increasing requested bytes
through the next append. The [base](https://github.com/mingley/pure-protobuf/commit/2213ac4edf8d7bee09772aebc49bb7a8bac8017f)
uses the same generated `Rpc32` schema and benchmark inputs.

On the first write the parsed `pbrs` message still holds the packed
field as bytes. It decodes the IDs, encodes the field and produces
an owned output. Prost 0.14.4 already decoded its IDs during parsing,
so its first write allocates just the output. Include parsing in the
comparison when deciding how to forward a received message.

| Last ID | Stage | Requests before → after | Requested bytes before → after |
| --- | --- | ---: | ---: |
| `128` | Decode | 1 → 1 | 64 → 64 |
| | Encode | 2 → 1 | 24 → 16 |
| | Output | 1 → 1 | 12 → 12 |
| | **Total** | **4 → 3** | **100 → 92** |
| `-1` | Decode | 2 → 2 | 96 → 96 |
| | Encode | 2 → 1 | 26 → 18 |
| | Output | 1 → 1 | 20 → 20 |
| | **Total** | **5 → 4** | **142 → 134** |

## Why reserve 18 bytes for a negative ID?

[`encode_varint`](../../../src/wire.rs) appends a whole varint at
once. Eight one-byte IDs fill the initial eight bytes. The next ID
can take two to five bytes for a positive value or ten for a negative.
A negative value goes straight from eight to 18 bytes. Reserving 16
instead would cause another growth to 32 and request 48 bytes in all.

The [writer](../../../src/packed.rs) looks only at the first wider
ID after the short prefix. With more than eight one-byte IDs, the
buffer would already hold at least 16 bytes. A single varint then
needs at most one doubling. Matching that capacity leaves the same
room for later IDs and edits. Calls with existing output capacity,
fewer than eight initial one-byte IDs or no wider ID keep their
previous behavior. Validation and the wire format are unchanged.

On the first write ending in `128`, the encoder went from 410 to
296 inclusive instructions per call. The prefix helper itself went
from 238 to 251. Avoiding the subsequent buffer growth paid for the
extra work. The decoder stayed at about 387. The profiles include
allocator work.

| Shared input, eight short IDs | Before | After |
| --- | --- | --- |
| First write ending in `128` | [Profile](old/sharelatefirst9.svg) | [Profile](new/sharelatefirst9.svg) |
| First write ending in `-1` | [Profile](old/sharelastnegfirst9.svg) | [Profile](new/sharelastnegfirst9.svg) |
| Parse and forward, ending in `128` | [Profile](old/sharelateforward9.svg) | [Profile](new/sharelateforward9.svg) |

## How does it compare with Prost?

Unless stated otherwise, the message only contains IDs 1 through 8
followed by `128`, and the input uses shared bytes. Both libraries
read the same validated fixture and return fresh owned output for
writes. The first write starts with an already parsed message.
Instruction estimates are rounded to the nearest integer.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| First write | 4 → 3 | 100 → 92 | 1,498 → 1,384 | 1 / 12 / 727 |
| Parse and sum | 3 → 3 | 392 → 392 | 1,381 → 1,381 | 3 / 112 / 1,672 |
| Parse and forward | 6 → 5 | 428 → 420 | 2,255 → 2,141 | 4 / 124 / 2,341 |
| Parse, sum, append 99 and write | 6 → 5 | 429 → 421 | 2,407 → 2,293 | 4 / 125 / 2,475 |
| Full message, first write | 4 → 3 | 155 → 147 | 2,159 → 2,048 | 1 / 67 / 1,678 |
| Full message, parse and forward | 12 → 11 | 1,422 → 1,414 | 6,210 → 6,096 | 13 / 543 / 7,319 |
| Seven short IDs then 128, first write | 5 → 5 | 83 → 83 | 1,787 → 1,787 | 1 / 11 / 684 |
| Nine short IDs then 128, first write | 3 → 3 | 93 → 93 | 1,405 → 1,419 | 1 / 13 / 774 |
| 15 short IDs then 128, first write | 5 → 4 | 247 → 231 | 2,094 → 1,831 | 1 / 19 / 1,044 |
| 16 short IDs then 128, first write | 5 → 4 | 260 → 244 | 2,000 → 1,736 | 1 / 20 / 1,087 |
| 17 short IDs then 128, first write | 4 → 4 | 245 → 245 | 1,761 → 1,774 | 1 / 21 / 1,134 |
| Eight short IDs then i32::MAX, first write | 4 → 3 | 103 → 95 | 1,585 → 1,474 | 1 / 15 / 761 |
| Eight short IDs then -1, first write | 5 → 4 | 142 → 134 | 1,932 → 1,807 | 1 / 20 / 804 |
| Nine short IDs then -1, first write | 5 → 4 | 177 → 161 | 2,111 → 1,799 | 1 / 21 / 851 |
| 15 short IDs then -1, first write | 5 → 4 | 255 → 239 | 2,212 → 1,901 | 1 / 27 / 1,121 |
| Eight short IDs then 128 and -1, first write | 6 → 5 | 174 → 166 | 2,258 → 2,144 | 1 / 22 / 864 |

**Prost won all 24 first writes. None of these 71 cases hit 3×.**
Across both CPU and elapsed time on both runs, cases behind Prost
fell from 59 to 47. The new runtime led on all four comparisons in
19 cases, with mixed results in five. The panel targets changes in
ID width and buffer growth. It does not represent all protobuf tasks.

For IDs 1 through 8 followed by `128`, the first write reached
0.416–0.428× Prost on CPU. Including parsing brought forwarding to
0.951–0.979×. With the full message, forwarding reached 1.10–1.13×
Prost, although the first write still took longer. No transport runs
are included in these ratios.

Each pair below gives CPU ratios on logical CPUs 4 and 2 on one
host. Values above 1 favor the new runtime. The last column gives
the range over four comparisons with two links on each CPU.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| First write | 1.070 / 1.046 | 0.428 / 0.416 | 1.025–1.063 |
| Parse and sum | 0.998 / 1.031 | 1.014 / 1.019 | 0.974–1.010 |
| Parse and forward | 1.061 / 1.069 | 0.951 / 0.979 | 1.026–1.057 |
| Parse, sum, append 99 and write | 1.057 / 1.065 | 0.935 / 0.939 | 0.971–1.062 |
| First write with borrowed input | 1.043 / 1.042 | 0.433 / 0.414 | 0.975–1.024 |
| Full message, first write | 0.981 / 0.962 | 0.696 / 0.674 | 0.898–1.011 |
| Full message, parse and forward | 1.023 / 1.015 | 1.103 / 1.134 | 0.952–1.033 |
| Nine one-byte IDs, first write | 1.011 / 0.962 | 0.454 / 0.417 | 0.961–1.006 |
| Seven short IDs then 128, first write | 1.029 / 1.010 | 0.355 / 0.342 | 0.970–1.042 |
| Seven short IDs then 128, forward | 1.021 / 1.039 | 0.691 / 0.721 | 0.995–1.021 |
| Nine short IDs then 128, first write | 0.938 / 0.932 | 0.434 / 0.431 | 0.931–0.966 |
| 15 short IDs then 128, first write | 1.126 / 1.081 | 0.488 / 0.451 | 1.066–1.173 |
| 16 short IDs then 128, first write | 1.157 / 1.191 | 0.502 / 0.499 | 1.048–1.129 |
| 17 short IDs then 128, first write | 0.988 / 0.988 | 0.512 / 0.510 | 0.958–0.988 |
| Eight short IDs then i32::MAX, first write | 1.121 / 1.009 | 0.446 / 0.420 | 1.022–1.067 |
| Eight short IDs then -1, first write | 1.052 / 1.057 | 0.382 / 0.360 | 1.009–1.058 |
| Nine short IDs then -1, first write | 1.211 / 1.152 | 0.409 / 0.365 | 1.093–1.161 |
| 15 short IDs then -1, first write | 1.185 / 1.177 | 0.499 / 0.491 | 1.020–1.164 |
| Eight short IDs then 128 and -1, first write | 1.018 / 1.036 | 0.343 / 0.337 | 0.975–1.032 |
| Mixed 26-ID edit | 1.028 / 1.042 | 1.048 / 1.058 | 1.015–1.041 |
| Full message, 16 negative IDs, first write | 1.019 / 0.951 | 0.588 / 0.541 | 0.909–1.009 |

## What did the longer runs show?

**The first write got faster for eight short IDs then `128` and
slower for nine short IDs then `128`.** In the ten-ID message the
old buffer already had room for the final two bytes. Computing the
new reservation adds work there. This case ran slower on both clocks
and both CPUs, including both links in the repeats. Keep it as a
control. The mixed 26-ID edit improved slightly on both links.

We compared two ways to size the output. One kept the previous
prefix search, read the first wider value again and handled two-byte
IDs separately. The selected version keeps the first wider value
from the scan and uses [`varint_len`](../../../src/wire.rs) for all
widths. The table gives the range of base / candidate CPU time over
both CPUs and links. A number above 1 means the candidate was faster.

| Operation | Separate two-byte check | Keep the value from the scan |
| --- | ---: | ---: |
| First write, eight short IDs then `128` | 0.969–1.020 | 1.031–1.046 |
| First write, nine short IDs then `128` | 0.919–0.947 | 0.955–0.970 |
| First write, thirteen short IDs then `128` | 0.904–0.967 | 0.968–0.987 |
| Forward eight short IDs then `128` | 1.045–1.085 | 1.013–1.029 |
| Full message, first write with the same IDs | 0.953–1.040 | 1.013–1.041 |
| Full message, forward with the same IDs | 1.025–1.049 | 1.002–1.020 |
| First write, eight short IDs then `-1` | 1.027–1.052 | 1.018–1.040 |
| Mixed 26-ID edit | 1.002–1.031 | 1.010–1.027 |

We chose the scan because the first-write improvement repeated on
both links and the two nearby losses were smaller. The separate
two-byte check saved more CPU on forwarding. Both versions made
the same number of allocation requests on these cases.

The [longer comparison](followup.json.gz) used the same two CPUs
and four pbrs binaries as the ten-block repeat. It ran 24 blocks per
CPU with 16,384 operations per block. The [alternative](held/alternative/followup.json.gz)
used the same base and an independently compiled candidate.

```sh
study=docs/evidence/packed-mixed-write-20261214
python3 -B "$study/followup.py"
python3 -B "$study/followup.py" --alternative
```

## What happened to the slowest calls?

The first-write median for the nine-ID example fell from 110 to
100 ns. Its p99 rose 10 ns on CPU 4 and fell 30 ns on CPU 2. The
forwarding p99 fell 20 and 21 ns. For the ten-ID control, first-write
p99 increased by 1 and 90 ns. Full-message forwarding also had mixed
tails, including a 300 ns increase on CPU 2. These are 1,024 samples
per build, operation and CPU, with clock overhead included. The
timer alone measured 20 ns at p50 and 40 ns at p99 on both runs.

| Operation, p50 / p99 in ns | Before, CPU 4 | After, CPU 4 | Before, CPU 2 | After, CPU 2 |
| --- | ---: | ---: | ---: | ---: |
| First write | 110 / 851 | 100 / 861 | 110 / 881 | 100 / 851 |
| Parse and sum | 120 / 211 | 120 / 210 | 120 / 211 | 120 / 210 |
| Parse and forward | 171 / 281 | 170 / 261 | 170 / 271 | 170 / 250 |
| Parse, sum, append 99 and write | 181 / 280 | 180 / 280 | 181 / 290 | 181 / 270 |
| Full message, first write | 140 / 991 | 140 / 931 | 140 / 972 | 140 / 1002 |
| Full message, parse and forward | 471 / 1022 | 461 / 651 | 471 / 671 | 471 / 971 |
| Nine one-byte IDs, first write | 100 / 831 | 100 / 821 | 100 / 842 | 100 / 851 |
| Seven short IDs then 128, forward | 200 / 310 | 200 / 330 | 200 / 321 | 200 / 321 |
| Nine short IDs then 128, first write | 100 / 821 | 101 / 822 | 100 / 831 | 101 / 921 |
| 15 short IDs then 128, first write | 140 / 911 | 130 / 952 | 140 / 971 | 130 / 951 |
| 16 short IDs then 128, first write | 140 / 1353 | 130 / 1523 | 140 / 1412 | 121 / 1372 |
| Eight short IDs then -1, first write | 130 / 841 | 120 / 842 | 130 / 881 | 120 / 842 |
| Eight short IDs then 128 and -1, first write | 151 / 1612 | 150 / 1622 | 151 / 1553 | 150 / 1482 |
| Mixed 26-ID edit | 370 / 501 | 370 / 491 | 370 / 500 | 371 / 491 |
| Full message, 16 negative IDs, first write | 251 / 1863 | 260 / 1713 | 251 / 1833 | 261 / 1963 |

## Which checks caught regressions?

The [dev-loop rule](../../../bench/devloop/src/main.rs) requires a
reduction of at least 2% in instructions or allocation requests on
the target. Hold a change if any pbrs case adds over 1% in instructions,
requests or requested bytes. A change to decoded values, output bytes
or error behavior also requires rollback.

Two designs saved an allocation after eight one-byte IDs but added
too much work after nine. The latter case already fits in 16 bytes.
The first design calculated the previous capacity, the exact width
and the required growth on every mixed run. It missed the limit on
five of 81 checks. Rounding the required size directly and handling
the 18-byte case separately still missed once. The separate two-byte
check and the scan both passed. The scan adds 14 instructions to
a base of 1,405 on the ten-ID case, just inside the 1% limit. The
work report rounds this to 1.00% after checking the exact counts.

| First write with final `128` | Eight preceding IDs, instructions | Nine preceding IDs, instructions |
| --- | ---: | ---: |
| Base | 1,498 | 1,405 |
| [Calculate growth](held/first.json.gz) | 1,396 | 1,427 (+1.57%) |
| [Round the full width](held/rounded.json.gz) | 1,391 | 1,420 (+1.07%) |
| [Direct two-byte check](held/alternative/new/work.json.gz) | 1,380 | 1,411 (+0.43%) |
| [Keep the scanned value](new/work.json.gz) | 1,384 | 1,419 (+0.996%) |

Inspect the first two trials and the selected version from the
repository root. The `--work` reports include instructions, allocation
requests and total requested bytes. `--all` includes CPU and elapsed
ratios. `recheck` compares both links of the old and new consumers.

```sh
study=docs/evidence/packed-mixed-write-20261214
python3 -B "$study/held/check.py"
python3 -B "$study/suffix.py" report --work
python3 -B "$study/suffix.py" controls report --work
python3 -B "$study/suffix.py" edges report --work
python3 -B "$study/suffix.py" original report --work
python3 -B "$study/suffix.py" report --all
python3 -B "$study/suffix.py" recheck
python3 -B "$study/suffix.py" stages
```

The 71 timed cases and 357 additional controls cover all 390 distinct
cases in the [preceding experiment](../packed-mixed-read-20261214/README.md)
and 38 new ones. A separate 22 first writes cover five- and ten-byte
values near growth boundaries. The four cases from the original
consumer use its own binaries.

The writer saved an allocation in 43 of 71 timed cases. Of these,
41 also used at least 2% fewer instructions. Another 14 of 357 controls
and 12 of 22 boundary checks improved on both measures. None of
the 454 comparisons added allocation requests or requested bytes.
The largest instruction increase was the ten-ID control above.

The original consumer had two of four cases behind Prost and none at
3× on both clocks and CPUs, before and after. Run `original report --all`
and `original recheck` with `suffix.py` to inspect those cases.

Review the [primary cases before](old/work.json.gz) and [after](new/work.json.gz),
the [additional controls before](controls/old/work.json.gz) and
[after](controls/new/work.json.gz), the [boundary checks before](edges/old/work.json.gz)
and [after](edges/new/work.json.gz), and the [original consumer before](original/old/work.json.gz)
and [after](original/new/work.json.gz).

## Next experiment

**Can a forward skip decoding and re-encoding the IDs?** The first
write still allocates decoded IDs and a packed buffer before producing
the result. Run `python3 -B docs/evidence/packed-mixed-write-20261214/suffix.py report sharelatefirst9`.
Compare with `sharelateforward9` and `sharelatefullforward9` to include
the cost of validation and owning the input. Profile those two
allocations separately before changing [`Packed::packed_bytes`](../../../src/packed.rs).

Start with an untouched, single packed run of one- and two-byte
values. Prove that each value has the shortest valid encoding before
reusing the original bytes. Leave longer values and merged or edited
fields on the normal path first. The wide-varint shortcut alone would
be incorrect for `int32`. For example, `ff ff ff ff 0f` is a minimal
unsigned varint, but reads as `-1` in this field and must serialize
as ten bytes. The [peer cases](suffix.py.inc) include that example.
Keep [normalization](../../../src/packed/wire_tests.rs), split runs,
truncation, both input owners and clone isolation as controls.

Measure parse alone, a second write, a first read and an edit after
forwarding. Skipping a decode at write time can defer the same work
to the next read. Track retained input bytes and p99 too. The
[gap audit](../../gap-audit.md) keeps direct upb C, generated C++,
reflection and gRPC measurements separate.

## Rebuild the comparison

Use a clean scratch directory on Linux with dependencies cached and
both revisions available. This run used Rust 1.100.0, Python 3.12,
protoc 35.1 and Valgrind 3.24.0 on one AMD EPYC 9V74. Replace 4 and 2
with two logical CPUs available to your process. Start at the
repository root.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-mixed-write-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" d9b3da13490a5c32a7aac63b87f6af4c084ba947
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/suffix.py" controls report --results controls --work
    python3 -B "$study/suffix.py" edges report --results edges --work
    python3 -B "$study/suffix.py" report --results . --work
    (
        cd original
        python3 -B "$study/suffix.py" original report --results . --work
        python3 -B "$study/suffix.py" original collect --cpus 4 2
        python3 -B "$study/suffix.py" original recheck --cpus 4 2
    )
    python3 -B "$study/suffix.py" collect --cpus 4 2
    python3 -B "$study/suffix.py" recheck --cpus 4 2
    python3 -B "$study/suffix.py" report --results . sharelatefirst9
    mkdir followup
    cd followup
    ln -s ../old old
    ln -s ../new new
    python3 -B "$study/followup.py" --cpus 4 2
)
```

The [builder](build.sh) reuses the [previous setup](../packed-int32-write-20261214/build.sh)
and adds the same [suffix patterns](suffix.rs.inc) to both builds.
The generated schema, compiler, `Cargo.lock` and consumer stay fixed.
Only `src/packed.rs` changes. The [consumer](../packed-byte-sibling-20261214/consumer.rs)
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

### Rebuild a discarded version

The [growth calculation](held/first.patch), [rounded size](held/rounded.patch)
and [separate two-byte check](held/direct.patch) each apply to the same
base. From the repository root, use a temporary Git index to obtain a
tree for a trial. This leaves the checkout and its staged files alone.

```bash
trial=$(
    set -e
    scratch=$(mktemp -d)
    export GIT_INDEX_FILE="$scratch/index"
    git read-tree 2213ac4edf8d7bee09772aebc49bb7a8bac8017f
    git apply --cached docs/evidence/packed-mixed-write-20261214/held/direct.patch
    git write-tree
)
```

In the rebuild commands above, replace the revision argument to
`build.sh` with `"$trial"`. Use a fresh scratch directory for each
comparison. The saved 81-case checks for the first two versions
cover a subset of the work reports.

## Check correctness

Run from a clean checkout with the [pinned Google tools](../../../vendor/google/PIN)
and Python protobuf 7.35.1 using upb.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_
cargo test --locked -p pbrs --lib normalization_matches_legacy_for_all_varint_codecs
bash docs/evidence/packed-mixed-write-20261214/peers.sh
```

The [storage tests](../../../tests/repeated_storage.rs) compare the
packed writer with scalar appends into fresh and caller-provided
buffers. They check both encoded bytes and cumulative allocation
costs, including a second append. Both generated input paths used
four requests for the nine-ID example before the change and now
pass the bound of three. A second write of the unmodified message
still requests only the output.

The [peer check](peers.sh) adds [264 rows](suffix.py.inc) for wider
values, split fields and truncated final values. Both input paths
matched 1,488 Python upb rows including 294 expected parse errors.
C++ `protoc` checked 872 of those rows. Successful cases compare
canonical output, serialized size, a clone and an independent edit.

All 13 bundled bindings matched regeneration. [Google conformance](conformance.json)
passed three times through Edition 2023 with 5,631 binary and JSON
cases and 909 text cases per run, with zero skips. [Edition 2024](../../edition-2024.md)
needs its own checks.

The shared Rust runner passed 248 tests across 19 upstream suites
and one local suite with seven documented exclusions. Focused Rust
tests passed on 1.100.0 (396) and 1.85.0 (347). All 28 storage tests
without default features and 13 compatibility tests passed, including
the isolated offline consumer. Clippy, Cargo Deny, rustdoc and the
embedded `alloc-only` compile check passed. This run excludes embedded
execution, Miri, fuzzing, human guide testing and release qualification.
