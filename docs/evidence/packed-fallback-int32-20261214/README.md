# Forwarding up to 32 bytes of packed int32 values

A single negative `int32` can change how much work serialization
does. IDs 1 through 8 followed by `128` need ten payload bytes.
Replace `128` with `-1` and the payload grows to 18 bytes. The
[previous writer](../packed-forward-int32-20261214/README.md)
reused the first payload and rebuilt the second.

**PK-04az · local dev-loop measurements · December 14, 2026.**

This experiment compares `6026cdb5da8b8c6da3689d9f8f6d88595f95cabe`
with `173bae932fd1a5bb0f56fc41e954ce3b859255d1`. This is a generated Rust bindings
comparison against Prost 0.14.4. It measures an in-process operation.
The direct C and C++ kernels, reflection and gRPC need their own
measurements.

**Replay a comparison.** From the repository root, run the saved
comparisons with Python. The first command shows the 18-byte case.
The next two compare forwarding a ten-byte field from a borrowed
slice and a shared frame. Read [the caller guide](../../benchmarks.md#forward-a-packed-field)
for an example that keeps the output buffer between messages.

```sh
study=docs/evidence/packed-fallback-int32-20261214
python3 -B "$study/fallback.py" report sharelastnegfirst9
python3 -B "$study/fallback.py" report lateforward9
python3 -B "$study/fallback.py" report sharelateforward9
python3 -B "$study/comparison.py" --all
```

## What changed

The [writer](../../../src/packed.rs) can reuse one shared, unread run
spanning up to two 16-byte decode windows. It still checks minimal
encoding and sign extension before copying the bytes. A previous
read, a private or merged run, a longer payload or a value that
needs normalization takes the regular path. The limit counts
payload bytes, excluding the tag and length. It bounds the cost
of checking whether reuse is possible.

On the regular path, the writer gets the values before initializing
the encoding cache. Previously one initializer could run inside the
other. A reader may populate the values while two writers are deciding
whether to reuse the bytes. Each writer uses the encoding that won
initialization. A subsequent edit invalidates it. This keeps the
[concurrent and boundary cases](../../../tests/repeated_storage.rs)
on the existing cache representation.

## Results on the generated Rpc32 message

The 18-byte
first write used one allocation instead of four. Across both clocks
and CPUs, the previous pbrs took **3.121–3.297×** as long as this
version. On the repeat it took 3.069–3.245× as long. Against Prost,
the same operation reached **1.063–1.107×**. It missed the 3× goal.

Unless the row says otherwise, the input is shared, with eight
one-byte IDs and a final `128`. The full message adds strings,
metadata, a map and a bytes field. Each pair shows the CPU-time
ratio on logical CPUs 4 and 2. The repeat column spans both CPUs
and both executable links. Above 1 favors this version of pbrs.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| First write | 1.130 / 1.099 | 1.193 / 1.150 | 1.074–1.143 |
| Second write | 1.055 / 1.059 | 2.114 / 2.148 | 0.989–1.081 |
| Parse and forward | 1.081 / 1.085 | 1.303 / 1.325 | 1.026–1.084 |
| Forward, then sum | 1.038 / 1.025 | 1.050 / 1.035 | 1.033–1.073 |
| Forward, append 99 and write | 1.066 / 1.045 | 0.947 / 0.941 | 1.022–1.071 |
| Parse only | 1.005 / 1.038 | 1.303 / 1.323 | 0.960–1.035 |
| Parse and sum | 1.006 / 0.995 | 1.024 / 1.016 | 0.955–1.026 |
| Parse, sum, append 99 and write | 1.083 / 1.031 | 0.943 / 0.924 | 0.987–1.053 |
| Borrowed input, first write | 0.946 / 1.045 | 0.402 / 0.400 | 1.033–1.102 |
| Borrowed input, forward and sum | 1.024 / 1.035 | 1.086 / 1.126 | 1.035–1.054 |
| Borrowed input, forward | 1.107 / 1.065 | 1.167 / 1.160 | 1.056–1.088 |
| Full message, first write | 1.013 / 1.068 | 1.459 / 1.620 | 1.027–1.084 |
| Full message, forward | 1.020 / 0.984 | 1.175 / 1.167 | 0.978–1.010 |
| Full message, forward and edit | 0.996 / 1.010 | 1.180 / 1.184 | 0.993–1.042 |
| Nine copies of 127, first write | 1.267 / 1.284 | 1.413 / 1.400 | 1.208–1.343 |
| Five copies of 300, first write | 1.179 / 1.189 | 0.923 / 0.908 | 1.134–1.192 |
| Eight IDs then -1, first write | 3.235 / 3.121 | 1.107 / 1.073 | 3.069–3.230 |
| Eight IDs then i32::MAX, first write | 1.147 / 1.119 | 1.168 / 1.157 | 1.095–1.147 |
| Nine IDs then 128, first write | 1.127 / 1.140 | 1.255 / 1.275 | 1.079–1.154 |
| Mixed 26-ID edit | 1.036 / 1.025 | 1.070 / 1.084 | 1.001–1.029 |

### Where Prost still leads

Of the 34 paired operations, pbrs took less CPU and elapsed time in
25 on both CPUs. Eight favored Prost, down from ten on the base.
Forwarding five copies of `300` split by CPU. No operation reached
3× Prost.

- **Borrowed first write.** Prost decoded the field while parsing.
  Writing the already parsed pbrs message took about 2.5 times as
  much CPU as Prost. Compared with the previous pbrs, the first
  write was mixed on the first run and faster on repeat. Including
  parsing and drop changed the comparison. For borrowed forwarding,
  base / new was 1.065–1.107× and Prost / new was 1.157–1.167×.
  Including the sum after forwarding gave 1.024–1.035× and
  1.082–1.126× respectively.
- **Editing after forwarding.** Four of five edits after forwarding
  still favored Prost. This affected the nine IDs ending in `128`
  with either input type, nine copies of `127` and five copies of
  `300`. The three remaining losses were the first write and the
  sum after forwarding for five copies of `300`, and reading and
  editing the nine shared IDs without a prior write.
- **Full messages.** Shared 16-ID forwarding slowed in the primary
  executable (base / new 0.961–0.992×), with a mixed repeat
  (0.959–1.002×). No case was more than 2% slower than the base on
  every clock, CPU and repeat link. That does not rule out a
  regression on a particular build. In the [separately linked
  consumer](original/paired.json.gz), both full-message forwards
  led Prost. Reading one ID from a 1,025-byte frame and parsing a 64 KiB frame
  still trailed it. None of those four controls reached 3×.

### CPU, elapsed time, p50 and p99

Each cell shows those four values in nanoseconds. The first two are
medians of per-operation batch times. The last two are individual
elapsed samples. The timer itself measured 20 ns at p50 and 40 ns
at p99 on both CPUs. Small differences in the tails need fresh runs.
The 18-byte first write cut p99 from 851–891 ns to 160–170 ns.
The faster Prost build still had a lower p99. Borrowed forwarding
improved batch time but its p99 rose from 260 to 300 ns on CPU 4.

| Operation | CPU | Previous pbrs | Updated pbrs | Prost in base | Prost in candidate |
|---|---:|---:|---:|---:|---:|
| Borrowed first write | 4 | 117.2 / 116.0 / 110 / 871 | 120.5 / 118.7 / 101 / 871 | 48.6 / 46.7 / 61 / 140 | 48.5 / 46.2 / 61 / 150 |
| Borrowed first write | 2 | 119.6 / 119.7 / 110 / 832 | 116.6 / 116.3 / 100 / 822 | 49.3 / 48.7 / 70 / 140 | 46.7 / 46.2 / 61 / 160 |
| Borrowed forward | 4 | 142.7 / 141.8 / 150 / 260 | 128.5 / 127.7 / 141 / 300 | 157.6 / 156.6 / 161 / 310 | 153.7 / 152.0 / 161 / 311 |
| Borrowed forward | 2 | 138.9 / 138.7 / 150 / 261 | 129.7 / 129.4 / 141 / 260 | 153.1 / 153.0 / 170 / 310 | 154.4 / 154.9 / 170 / 340 |
| Borrowed forward and sum | 4 | 149.4 / 148.6 / 151 / 240 | 141.6 / 140.6 / 150 / 241 | 158.6 / 157.0 / 170 / 321 | 157.4 / 155.7 / 170 / 291 |
| Borrowed forward and sum | 2 | 142.6 / 142.4 / 151 / 240 | 137.4 / 137.2 / 150 / 240 | 156.0 / 155.6 / 170 / 280 | 156.7 / 156.2 / 170 / 280 |
| Shared ending in -1 | 4 | 145.6 / 144.3 / 130 / 851 | 45.0 / 43.5 / 70 / 170 | 52.2 / 50.5 / 70 / 150 | 50.0 / 48.1 / 70 / 151 |
| Shared ending in -1 | 2 | 146.9 / 146.6 / 130 / 891 | 46.2 / 46.1 / 70 / 160 | 51.6 / 51.0 / 70 / 140 | 50.6 / 50.2 / 70 / 141 |
| First write | 4 | 45.3 / 44.2 / 60 / 130 | 40.0 / 38.9 / 60 / 150 | 48.6 / 46.6 / 61 / 130 | 47.8 / 46.0 / 61 / 151 |
| First write | 2 | 45.5 / 45.1 / 61 / 130 | 41.0 / 40.7 / 60 / 140 | 47.4 / 46.9 / 61 / 121 | 48.5 / 48.0 / 61 / 160 |
| Second write | 4 | 23.9 / 22.9 / 40 / 90 | 22.9 / 21.6 / 40 / 90 | 48.6 / 46.9 / 70 / 140 | 48.2 / 46.2 / 70 / 140 |
| Second write | 2 | 23.2 / 22.8 / 40 / 90 | 21.8 / 21.5 / 40 / 90 | 48.2 / 47.7 / 70 / 140 | 48.2 / 47.8 / 70 / 131 |
| Forward | 4 | 124.8 / 124.1 / 140 / 250 | 116.0 / 115.1 / 131 / 210 | 157.6 / 156.3 / 170 / 341 | 154.8 / 153.7 / 161 / 330 |
| Forward | 2 | 124.9 / 124.7 / 140 / 231 | 114.8 / 114.6 / 131 / 221 | 152.7 / 152.4 / 170 / 341 | 152.5 / 152.3 / 170 / 330 |
| Forward and sum | 4 | 155.5 / 154.7 / 170 / 271 | 151.3 / 150.3 / 160 / 250 | 157.8 / 156.4 / 170 / 311 | 164.2 / 162.4 / 170 / 320 |
| Forward and sum | 2 | 154.0 / 153.8 / 170 / 240 | 148.6 / 148.3 / 161 / 250 | 155.4 / 155.2 / 170 / 311 | 158.8 / 158.4 / 170 / 310 |
| Forward and edit | 4 | 228.5 / 227.5 / 230 / 350 | 218.0 / 217.1 / 220 / 311 | 211.3 / 209.5 / 220 / 351 | 210.8 / 209.2 / 220 / 340 |
| Forward and edit | 2 | 227.0 / 227.0 / 230 / 311 | 220.7 / 221.0 / 221 / 351 | 208.3 / 208.5 / 220 / 370 | 205.1 / 204.8 / 220 / 361 |
| Full message, forward | 4 | 437.2 / 436.2 / 430 / 801 | 425.6 / 424.7 / 431 / 601 | 512.8 / 511.5 / 511 / 1121 | 498.2 / 497.1 / 511 / 681 |
| Full message, forward | 2 | 421.0 / 421.0 / 421 / 581 | 431.5 / 432.5 / 431 / 611 | 519.3 / 519.3 / 511 / 701 | 502.6 / 502.5 / 511 / 691 |

## Instructions and allocation requests

We tested whether preparing values before initializing the encoded
buffer would recover the three borrowed operations, and whether a
second window could remove intermediate allocations on the shared
18-byte write. Only the latter met the [dev-loop work criterion](../../plan/world-class/README.md#worker-protocol).
The borrowed operations each spent nine more instructions and
allocated the same number of bytes. Lower elapsed time on those
paths alone would have been insufficient to ship the change.

Across 470 pbrs cases, 52 used at least 2% fewer instructions and 48
made fewer allocation requests. No case added requests or requested
bytes. The largest increase in instructions was 0.894% (783 to 790)
in `sharelatefullhot16`. Shared first writes ending in `-1` used
one request at 31 and 32 payload bytes, four at 33. The generated
tests check output past the cutoff. The [work comparison](comparison.py)
also reports the measured allocation counts on each side of it.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| First write | 1 → 1 | 12 → 12 | 686 → 686 | 1 / 12 / 727 |
| Second write | 1 → 1 | 12 → 12 | 275 → 273 | 1 / 12 / 727 |
| Parse and forward | 3 → 3 | 340 → 340 | 1,604 → 1,604 | 4 / 124 / 2,341 |
| Forward, then sum | 4 → 4 | 404 → 404 | 2,089 → 2,089 | 4 / 124 / 2,416 |
| Forward, append 99 and write | 6 → 6 | 433 → 433 | 2,939 → 2,946 | 5 / 137 / 3,142 |
| Parse only | 2 → 2 | 328 → 328 | 913 → 913 | 3 / 112 / 1,618 |
| Parse and sum | 3 → 3 | 392 → 392 | 1,381 → 1,381 | 3 / 112 / 1,672 |
| Parse, sum, append 99 and write | 5 → 5 | 421 → 421 | 2,290 → 2,297 | 4 / 125 / 2,475 |
| Borrowed input, first write | 3 → 3 | 92 → 92 | 1,380 → 1,389 | 1 / 12 / 727 |
| Borrowed input, forward and sum | 6 → 6 | 452 → 452 | 2,198 → 2,207 | 4 / 124 / 2,411 |
| Borrowed input, forward | 6 → 6 | 452 → 452 | 2,125 → 2,134 | 4 / 124 / 2,336 |
| Full message, first write | 1 → 1 | 67 → 67 | 1,352 → 1,351 | 1 / 67 / 1,678 |
| Full message, forward | 9 → 9 | 1,334 → 1,334 | 5,561 → 5,560 | 13 / 543 / 7,319 |
| Full message, forward and edit | 12 → 12 | 1,482 → 1,482 | 7,562 → 7,567 | 14 / 611 / 9,071 |
| Nine copies of 127, first write | 1 → 1 | 11 → 11 | 503 → 503 | 1 / 11 / 714 |
| Five copies of 300, first write | 1 → 1 | 12 → 12 | 665 → 665 | 1 / 12 / 599 |
| Eight IDs then -1, first write | 4 → 1 | 134 → 20 | 1,804 → 775 | 1 / 20 / 804 |
| Eight IDs then i32::MAX, first write | 1 → 1 | 15 → 15 | 732 → 732 | 1 / 15 / 761 |
| Nine IDs then 128, first write | 1 → 1 | 13 → 13 | 708 → 708 | 1 / 13 / 774 |
| Mixed 26-ID edit | 8 → 8 | 1,101 → 1,101 | 5,487 → 5,494 | 5 / 405 / 6,665 |

The [18-byte base profile](old/sharelastnegfirst9.svg) spent 43.6%
of its instruction window in `VarintI32::decode` and 17.8% in
`VarintI32::encode`. Decoding allocated and grew a vector. Encoding
allocated the packed buffer. The [new profile](new/sharelastnegfirst9.svg)
spent 40.4% of a smaller window in `canonical_i32_varints` and
allocated only the final output. Borrowed forwarding still spent
238 instructions per call in decoding and 296 in encoding.

| Other profiles | Before | After |
|---|---|---|
| Borrowed first write | [1,380](old/latefirst9.svg) | [1,389](new/latefirst9.svg) |
| Borrowed forward | [2,125](old/lateforward9.svg) | [2,134](new/lateforward9.svg) |
| Borrowed forward and sum | [2,198](old/latethenread9.svg) | [2,207](new/latethenread9.svg) |
| Shared forward | [1,604](old/sharelateforward9.svg) | [1,604](new/sharelateforward9.svg) |

Run these commands at the repository root to verify the saved data.

```sh
study=docs/evidence/packed-fallback-int32-20261214
python3 -B "$study/fallback.py" report --all
python3 -B "$study/fallback.py" recheck
python3 -B "$study/fallback.py" controls report --work
python3 -B "$study/fallback.py" original report --all
python3 -B "$study/fallback.py" original recheck
```

Roll back for a correctness failure, if the 18-byte first write
loses both its 2% instruction and allocation gains, or if any pbrs
case exceeds a 1% increase in instructions, requests or requested
bytes. Check each group against its own base.

| Work measurements | Before | After |
|---|---|---|
| 34 timed operations | [base](old/work.json.gz) | [candidate](new/work.json.gz) |
| 432 additional controls | [base](controls/old/work.json.gz) | [candidate](controls/new/work.json.gz) |
| 4 separately linked operations | [base](original/old/work.json.gz) | [candidate](original/new/work.json.gz) |

## Next experiment

Start with `latefirst9`. The borrowed writer still makes three
requests for 92 bytes. Prost needs one for 12 bytes. Try checking
a **private** canonical window only in `prepare_int32_bytes` and
borrowing its bytes directly. Check offset lookup costs on every
second write. The earlier [private-copy experiment](../packed-forward-int32-20261214/README.md#what-the-discarded-versions-tell-us)
rebuilt a private buffer and regressed five cases.

Compare `lateagain9`, `lateforward9`, `latethenread9` and
`latethenedit9` with their shared counterparts. Keep the full
work panel, including mixed reads and the 33-byte control, and
repeat both full-message links. Look for a reproducible p99 gain
on the borrowed first write. Keep overlong and sign-extended
normalization, races and edits covered. Revert if a later edit
allocates again just to decode an already normalized value.

## Why two windows

The [previous experiment](../packed-forward-int32-20261214/README.md#next-experiment)
identified four consistent timing losses. Three involved borrowed
input. The other was a shared first write ending in `-1`. Two
intermediate experiments used the previous 16-byte limit.

1. [Separate the initializers](held/split.patch). Three of the four
   targets ran faster on both clocks and CPUs. Borrowed forward
   and sum was mixed. Four second writes exceeded the 1%
   work limit in the 104-case screen. Shared IDs ending in `128`
   went from 275 to 279 instructions. Borrowed input went from
   266 to 271.
2. [Isolate preparation in a helper](held/prepared.patch). This
   avoided the second-write regression. It saved no allocations
   and cut instructions by 2% in zero of 470 cases. The 18-byte
   first write rose from 1,804 to 1,813 instructions. Borrowed
   forwarding got faster in both paired runs and the repeat even
   though instruction counts rose. Timing alone was insufficient.

The final change keeps that helper and extends the canonical check
to 32 bytes. The generated test for 18 bytes observed four requests
on the base. A direct call to `packed_bytes` on 17 shared one-byte
IDs needed three. The updated tests require one and zero respectively.
They also check canonical output and subsequent access at 31, 32 and
33 bytes. There is no evidence here for unlimited scanning.

Run `python3 -B docs/evidence/packed-fallback-int32-20261214/comparison.py --held`
for both screens, the full second work comparison and the timings.
Each patch applies independently to the base. To reproduce a trial
without changing your checkout, run the following from the repository
root. Substitute the printed tree ID for the new source in the
[rebuild steps](#rebuild-the-comparison).

```bash
(
    set -euo pipefail
    tmp=$(mktemp -d)
    export GIT_INDEX_FILE="$tmp/index"
    git read-tree 6026cdb5da8b8c6da3689d9f8f6d88595f95cabe
    git apply --cached docs/evidence/packed-fallback-int32-20261214/held/prepared.patch
    git write-tree
)
```

## Rebuild the comparison

From a checkout containing both commits, start at the repository
root. Use a fresh directory with the dependencies available. This run
used Rust 1.100.0 on Linux, protoc 35.1, Python 3.12 and Valgrind 3.24.
Replace 4 and 2 with two logical CPUs available to the process.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-fallback-int32-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 173bae932fd1a5bb0f56fc41e954ce3b859255d1
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/fallback.py" controls report --results controls --work
    python3 -B "$study/fallback.py" report --results . --work
    (
        cd original
        python3 -B "$study/fallback.py" original report --results . --work
        python3 -B "$study/fallback.py" original collect --cpus 4 2
        python3 -B "$study/fallback.py" original recheck --cpus 4 2
    )
    python3 -B "$study/fallback.py" collect --cpus 4 2
    python3 -B "$study/fallback.py" recheck --cpus 4 2
    python3 -B "$study/fallback.py" report --results . sharelastnegfirst9
)
```

The [builder](build.sh) keeps the schema, generated bindings,
`Cargo.lock` and [caller](../packed-byte-sibling-20261214/consumer.rs)
fixed. Only `src/packed.rs` changes. Both libraries validate the same
inputs, sum the same IDs and produce owned vectors. The default
comparison uses the same shared input. The borrowed control uses
slices on both sides. The harness checks output and edits before
timing. The [first and second writes](../packed-forwarding-20261214/writes.rs.inc)
walk distinct parsed messages, excluding setup and drop. Forwarding
includes parsing, writing and dropping. The [two later operations](../packed-forward-int32-20261214/after.rs.inc)
include that first write and either sum all IDs or append 99 and
write the updated message.

On one AMD EPYC 9V74, each CPU ran 16 randomized paired blocks.
[CPU 2](long.json.gz) ran four times as many iterations per block
as [CPU 4](paired.json.gz). Each ratio uses the median of the paired
ratios. The comparison takes the faster of two Prost builds for
each block and clock. Each p50 and p99 uses 1,024 individual calls.
The [repeat](recheck.json.gz) used ten blocks per CPU and two links
of each pbrs build. [Callgrind](profile.sh) instruction counts use
the difference between 1,000 and 500 iterations. Requested bytes
include reallocations. Peak memory, syscalls and copy counts need
separate measurements.

## Check correctness

Run with the [pinned Google tools](../../../vendor/google/PIN)
and Python protobuf 7.35.1 using upb.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_
cargo test --locked -p pbrs --lib normalization_matches_legacy_for_all_varint_codecs
python3 -B docs/evidence/packed-forward-int32-20261214/examples.py
bash docs/evidence/packed-mixed-write-20261214/peers.sh
```

Both [generated parse entry points](../../../tests/repeated_storage.rs)
test canonical integer and enum writes, including unknown enum values.
The [two wire examples](../packed-forward-int32-20261214/examples.py) also round trip through Google
upb and C++ with the expected normalization. The broader
[peer check](../packed-mixed-write-20261214/peers.sh) compares both
input paths with 1,488 Python upb cases, including 294 expected
parse errors. C++ `protoc` cross-checks 872 rows. Successful cases
cover serialized size, output bytes, cloning and editing a copy.

All 13 bundled bindings matched regeneration. [Google conformance](conformance.json)
passed three times through Edition 2023 with 5,631 binary and JSON
cases and 909 text cases per run, with zero skips. [Edition 2024](../../edition-2024.md)
needs its own checks.

The shared Rust runner passed 248 tests across 19 upstream suites
and one local suite with seven documented exclusions. Focused Rust
tests passed on 1.100.0 (399) and 1.85.0 (350). All 31 storage tests
without default features, 25 native [publication cell tests](../../../tests/alloc_cell.rs)
and 13 compatibility tests passed, including the isolated offline
consumer. Clippy, offline Cargo Deny and rustdoc passed. The
`alloc-only` runtime requires a bare-metal target. It compiled for
`thumbv7em-none-eabi`. This run excludes embedded execution, Miri,
fuzzing, human guide testing and release qualification.
