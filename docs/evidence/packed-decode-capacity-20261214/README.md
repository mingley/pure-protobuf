# Reading packed fields with negative IDs

**PK-04au · December 14, 2026 · local dev-loop measurements.** For 16 copies
of `-1`, updating the [pbrs runtime](https://github.com/mingley/pure-protobuf/commit/594cb61478532af738f599fc4e189f565ee0dd50)
saves two reallocations on the first read of a packed `int32` field.
Forwarding an unread field also decodes the IDs. The first write now
needs three requests, one each for the decoded IDs, the packed bytes
and the output. Existing generated code benefits from the update.

The [previous writer](../packed-negative-int32-20261214/README.md)
removed four growth steps when encoding. Our next hypothesis was that
proving the decoder would need 16 slots could save two more growth
steps and cut instructions on reads, first writes and forwarding.

**Try the saved comparison.** Run from the repository root. No build
is needed. Compare parsing and reading the IDs with the first write of
a message you have already parsed. The last command shows saved results
from a separate run with two links of each binary.

```sh
study=docs/evidence/packed-decode-capacity-20261214
python3 -B "$study/decode.py" report sharenegativefullread16
python3 -B "$study/decode.py" report sharenegativefullfirst16
python3 -B "$study/decode.py" report sharenegativefullforward16
python3 -B "$study/decode.py" report --all
python3 -B "$study/decode.py" recheck
```

## How close is pbrs to Prost?

**Parsing and summing 16 negative IDs moved from 0.930× / 0.911×
Prost to 1.045× / 1.054×.** Forwarding the same full message also
improved on both logical CPUs. A first write alone still favors Prost.

These are ratios of [base](https://github.com/mingley/pure-protobuf/commit/ab6a6e33958646d1961d34e90fbae38c4605e61d)
or Prost 0.14.4 CPU time to new pbrs CPU time. Above 1 favors the new
build. Pairs are CPUs 4 and 2 on one host. The last column gives the
range across both CPUs and both links of each binary in a separate run.
The first five rows use the same shared full message with 16 copies
of `-1`. The last four rows isolate the packed field.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| Parse and sum IDs | 1.129 / 1.135 | 1.045 / 1.054 | 1.119–1.152 |
| Parse and forward | 1.097 / 1.123 | 1.138 / 1.146 | 1.146–1.162 |
| Parse, sum, append 99 and write | 1.024 / 1.031 | 1.081 / 1.028 | 1.012–1.036 |
| First write after parsing | 1.075 / 1.119 | 0.621 / 0.576 | 1.039–1.175 |
| Repeat the write unchanged | 0.999 / 0.979 | 4.138 / 4.061 | 0.909–1.016 |
| Forward IDs 1 through 16 | 0.997 / 0.989 | 1.238 / 1.168 | 0.996–1.036 |
| First write with mixed widths | 0.962 / 0.993 | 0.500 / 0.498 | 0.982–1.029 |
| Sum 15 negative IDs then 9 short IDs | 1.122 / 1.152 | 1.006 / 0.996 | 1.076–1.126 |
| Sum 15 negative IDs then 10 short IDs | 1.106 / 1.125 | 1.008 / 0.973 | 1.099–1.123 |
| Sum 15 negative IDs then 11 short IDs | 1.013 / 0.981 | 1.152 / 1.138 | 0.952–1.030 |
| Sum 10 short IDs then 15 negative IDs | 1.025 / 1.029 | 0.921 / 0.925 | 1.021–1.047 |

**7 of 122 cases reached 3× Prost on both CPU and elapsed time
on both CPUs.** The base reached 6. The additional case was a cached
write of a message with positive IDs. It skipped the new code. 48
cases still trailed on both clocks and CPUs, down from 57. This
comparison covers generated Rust operations on one host. Kernel,
reflection, transport and release qualification remain separate.

Timing varies even on unchanged paths. In the [original
consumer](original/recheck.json.gz), reading one ID from a 1,025-byte
message took longer across both links despite unchanged instruction
and allocation counts. The base / new CPU ratio ranged from 0.955 to
0.994 on that repeat.

## What happened to latency?

The full message with negative IDs showed lower p50 and p99 for
reading, forwarding and editing. **First-write p99 rose on both CPUs**
to 1,903 ns. The two Prost builds measured 301–340 ns at p99 for the
same operation. Recheck the first write before making a tail-latency
claim. Timer p50 / p99 was 20 / 31 ns and 20 / 40 ns with zero recorded
throttling events.

| Operation, p50 / p99 in ns | Before, CPU 4 | After, CPU 4 | Before, CPU 2 | After, CPU 2 |
| --- | ---: | ---: | ---: | ---: |
| Parse and sum IDs | 481 / 661 | 450 / 631 | 481 / 711 | 441 / 621 |
| Parse and forward | 661 / 901 | 591 / 751 | 661 / 1,211 | 601 / 811 |
| Parse, sum, append 99 and write | 701 / 1,292 | 681 / 841 | 691 / 1,052 | 681 / 831 |
| First write after parsing | 280 / 1,773 | 251 / 1,903 | 280 / 1,803 | 251 / 1,903 |

## Where did the allocations go?

The [old](old/sharenegativefullfirst16.svg) and
[new](new/sharenegativefullfirst16.svg) first-write profiles show the
`VarintI32` decoder falling from 1,851 to 1,576 instructions per call.
Both reallocations inside it disappeared. Encoding held at 1,363.
On the full shared message, total instructions fell 6.17% on the first
write, 10.86% on a [read](new/sharenegativefullread16.svg) and
8.01% when [forwarding](new/sharenegativefullforward16.svg). Compare
the [base read](old/sharenegativefullread16.svg) and
[base forward](old/sharenegativefullforward16.svg) profiles.

The first four rows use the same full message. The last four isolate
the packed field. The first three of those vary the payload from 159
to 161 bytes with the short values at the end. The last row reverses
the 160-byte case. Each arrow compares the base and the new pbrs build.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| Parse and sum IDs | 11 → 9 | 1,379 → 1,331 | 6,650 → 5,928 | 12 / 476 / 7,352 |
| Parse and forward | 13 → 11 | 1,757 → 1,709 | 9,014 → 8,292 | 13 / 694 / 10,708 |
| Parse, sum, append 99 and write | 14 → 12 | 2,046 → 1,998 | 9,275 → 9,008 | 14 / 823 / 11,149 |
| First write after parsing | 5 → 3 | 490 → 442 | 4,460 → 4,185 | 1 / 218 / 3,435 |
| Sum 15 negative IDs then 9 short IDs | 6 → 4 | 568 → 520 | 3,521 → 3,246 | 4 / 240 / 3,671 |
| Sum 15 negative IDs then 10 short IDs | 6 → 4 | 568 → 520 | 3,556 → 3,281 | 4 / 240 / 3,708 |
| Sum 15 negative IDs then 11 short IDs | 3 → 3 | 456 → 456 | 2,691 → 2,694 | 4 / 240 / 3,745 |
| Sum 10 short IDs then 15 negative IDs | 5 → 5 | 608 → 608 | 3,370 → 3,396 | 4 / 240 / 3,712 |

## Why start at nine values?

Each negative `int32` takes ten bytes on the wire. A fresh `Vec<i32>` starts with
four slots on this path, then grows to eight and sixteen. If the
[decoder](../../../src/wire.rs) can prove the first nine values each
need ten bytes, all nine will be pushed individually. It can request
16 slots immediately, even if decoding fails on the tenth value. In the
[storage test](../../../tests/repeated_storage.rs), decoding nine
negative IDs used to request 112 bytes across three calls. It now
requests 64 bytes once.

The check only runs on **90 to 160 bytes** with no caller storage.
Shorter runs cannot contain nine ten-byte values. Above 160 bytes
the existing estimate already reserves from the minimum possible count.
The check looks for nine continuation bytes followed by 0 or 1 in each
group. The normal decoder still verifies the whole input and preserves
the prefix up to the first invalid value. Overflow in the first value
of the 160-byte test makes zero requests.

**Why check the continuation bits?** Eight negative IDs followed by
16 copies of `1` look plausible if we only check every tenth byte.
But the decoder appends those 16 short values as a block, growing
from 8 to 24 slots. Starting at 16 would grow to 32 instead. The
storage test covers both orders of growth, supplied buffers, truncation
and overflow at every position.

## Why check both ends?

The [first version](first.patch) checked ten-byte groups in reverse
order. Ten one-byte values followed by fifteen negative IDs put a
valid ten-byte value at each position it tested until the last one.
For `sharerearread25` the instruction count rose from 3,370 to 3,513
(+4.24%). Its [work report](first.json.gz) also failed on the first
write, forwarding and editing.

The [second version](second.patch) first tested the continuation bit
at the start of the first and ninth groups, then scanned forward. It
brought `sharerearread25` within budget, but alternating negative
and short IDs [failed at 17, 18 and 28 elements](second-controls.json.gz).
For `sharezigread17` instructions rose from 3,421 to 3,459 (+1.11%).

The new [check](../../../src/wire.rs) keeps the two continuation
tests, then checks groups from the ninth back to the first. This
rejects shorter runs early. The increases on those two reads fell to
0.77% and 0.67% respectively.

To replay either rejection, run the matching block below from the
repository root. Expect the reporter to exit with an error naming
the failed cases. To inspect either trial on the base revision, use
`git apply --unidiff-zero` with its patch.

```sh
study=docs/evidence/packed-decode-capacity-20261214
dir=$(mktemp -d)
mkdir "$dir/new" "$dir/old"
cp "$study/old/work.json.gz" "$dir/old/"
cp "$study/first.json.gz" "$dir/new/work.json.gz"
python3 -B "$study/decode.py" report --work --results "$dir"
```

```sh
study=docs/evidence/packed-decode-capacity-20261214
dir=$(mktemp -d)
mkdir "$dir/new" "$dir/old"
cp "$study/controls/old/work.json.gz" "$dir/old/"
cp "$study/second-controls.json.gz" "$dir/new/work.json.gz"
python3 -B "$study/decode.py" controls report --work --results "$dir"
```

## Acceptance and rollback

The [dev-loop rule](../../../bench/devloop/src/main.rs) requires at
least 2% fewer instructions or allocation requests on the target.
Roll back the reservation if any measured pbrs case adds more than
1% in instructions, requests or requested bytes in these comparisons,
or if the decoder changes values, error behavior or canonical output.
Replay the checks on the saved [base](old/work.json.gz) and
[candidate](new/work.json.gz) data.

```sh
study=docs/evidence/packed-decode-capacity-20261214
python3 -B "$study/decode.py" report --work
python3 -B "$study/decode.py" controls report --work
python3 -B "$study/decode.py" original report --work
```

In 24 of the 122 comparisons and 20 of the 124 [boundary
controls](controls/new/work.json.gz), both requests and instructions
fell by at least 2%. These sets overlap. The largest increase in
instructions was 0.81% when reading 16 IDs with a final two-byte
value. The four [original controls](original/new/work.json.gz) had
unchanged work counts. No case added an allocation request or
increased requested bytes. All three sets passed the limits.

## Next experiment

**Profile the first write of nine one-byte IDs.** Run
`python3 -B docs/evidence/packed-decode-capacity-20261214/decode.py report shareshortfirst9`.
The shared message with nine copies of `127` took five requests for
132 bytes. Prost needed one request for 11 bytes. The packed payload
is shorter than 16 bytes, so the [scalar decoder](../../../src/packed.rs)
pushes each value individually. Check the first read of that field
separately from encoding it and allocating the final output.

Try decoding a short run of known single-byte values together. Compare
7, 8, 9, 15, 16 and 17 bytes, a final two-byte or truncated value, and
a preallocated destination. Retain the checks for overflow and the
valid prefix on error. Measure first writes and full forwarding, with
both borrowed and shared input. Keep the 16-negative-ID control and
recheck its first-write p99 across both links before changing the
writer. A first sum with parsing outside the timer is still missing.

## Rebuild locally

This dev-loop comparison used an AMD EPYC 9V74 on Linux x86-64,
Rust 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12. Start at
the repository root with both revisions available. Cache the locked
dependencies and choose two logical CPUs that your process can use.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-decode-capacity-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 594cb61478532af738f599fc4e189f565ee0dd50
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/decode.py" controls report --results controls --work
    python3 -B "$study/decode.py" report --results . --work
    (
        cd original
        python3 -B "$study/decode.py" original report --results . --work
        python3 -B "$study/decode.py" original collect --cpus 4 2
        python3 -B "$study/decode.py" original recheck --cpus 4 2
    )
    python3 -B "$study/decode.py" collect --cpus 4 2
    python3 -B "$study/decode.py" recheck --cpus 4 2
    python3 -B "$study/decode.py" report --results . sharenegativefullread16
)
```

The [builder](build.sh) holds the generated schema, consumers,
`Cargo.lock` and build settings fixed. Only `src/wire.rs` changes between
timing builds. The [input patterns](lengths.rs.inc) extend
[PK-04at](../packed-negative-int32-20261214/README.md). Both libraries
receive identical bytes and return owned output for writes. The
[consumer](../packed-byte-sibling-20261214/consumer.rs) checks values,
serialized output, an edit and a clone before timing. A first write
starts [after parsing](../packed-forwarding-20261214/writes.rs.inc).
A read includes parsing and summing all IDs. A read with an edit
also appends 99 and serializes. Forwarding parses and serializes.

The [first CPU](paired.json.gz) and [second CPU](long.json.gz) each
ran 16 randomized paired blocks. CPU 2 used four times the batch length
of CPU 4. The reported ratios use medians of paired ratios with the
faster linked Prost control per block and clock. Each p50 and p99 uses
1,024 individual samples. [Repeat timings](recheck.json.gz) cover ten
blocks per CPU and a second link of each build. The four
[original controls](original/recheck.json.gz) use the earlier consumer
without the added operations. Instructions use the difference between
500 and 1,000 Callgrind iterations. A separate build counts allocation
requests including reallocations. Counts are cumulative across
requests and do not measure peak memory or retained input.

## Compatibility checks

Run from a clean scratch checkout with the [pinned tools](../../../vendor/google/PIN),
including Python protobuf 7.35.1 with upb.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_
cargo test --locked -p pbrs --lib packed_decode
bash docs/evidence/packed-decode-capacity-20261214/peers.sh
```

The [reference check](peers.sh) passed 872 upb rows, including 51
expected rejections. C++ `protoc` checked a subset of 256. The
script adds [60 rows](thresholds.py.inc) to
the [previous comparison](../packed-negative-int32-20261214/README.md#check-wire-compatibility).
It includes split payloads, reversed order, truncation and ten-byte
encodings of zero. The generated Rust test checks borrowed and
shared input, reserialization, a clone and an edit. Overflow with an
excess high bit in byte ten uses the [Rust scalar reference](../../../src/wire.rs)
because [the peers differ](../packed-ten-byte-20261212/README.md#compatibility)
on that input.

The [runtime checks](../packed-int32-write-20261214/README.md#runtime-checks)
use the same commands for this change. The generated bindings check
matched all 13 bundled files. The [conformance results](conformance.json)
for `594cb61` record 5,631 binary and JSON cases and 909 text cases in
each of three passes, with no skips or failures. The pinned v35.1 runner
covers through Edition 2023. [Edition 2024](../../edition-2024.md)
remains a separate qualification.

The shared runner passed 248 tests across 19 upstream suites and
one local suite with seven documented exclusions. Focused Rust tests
passed on 1.100.0 (392) and 1.85.0 (343). All 24 storage tests without
default features and all 13 code generation compatibility tests passed,
including the isolated offline consumer. Clippy, Cargo Deny, rustdoc
and the embedded `alloc-only` compile check passed. This run excludes
embedded execution, fuzzing, Miri, release qualification and human
testing of the guide.
