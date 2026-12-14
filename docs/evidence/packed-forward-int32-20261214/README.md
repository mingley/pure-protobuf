# Forwarding a packed int32 field and using it again

**PK-04ay · local dev-loop measurements · December 14, 2026.**

The [runtime change](https://github.com/mingley/pure-protobuf/commit/822ca1fd1357eb13bfc14598c62db1897dc41471)
lets a handler forward one short, unread, canonical packed `int32`
field directly from a retained shared buffer. [Try the generated API](../../benchmarks.md#forward-a-packed-field)
with the same schema and generated code.

**One shared message, IDs 1 through 8 then 128.** Compared with
[the base](https://github.com/mingley/pure-protobuf/commit/1ec3ec9573b93359e83872e145af91a36ce27bce),
the first write used one allocation instead of three. CPU time fell
from 110–112 ns to 44–45 ns. Including parsing, forwarding was
1.20–1.21× as fast as the base and 1.14–1.18× as fast as Prost
on this host. Borrowed input and longer messages can be slower.
The 3× goal remains open.

## Try it on saved data

Start in the repository root with Python 3. Pick the operation that
matches what the handler does. For IDs 1 through 8 followed by 128,
`first` starts with a parsed message, `again` starts after one write
and `forward` includes parsing. The last two operations do more
work after forwarding.

```sh
study=docs/evidence/packed-forward-int32-20261214
python3 -B "$study/forward32.py" report sharelatefirst9
python3 -B "$study/forward32.py" report sharelateagain9
python3 -B "$study/forward32.py" report sharelateforward9
python3 -B "$study/forward32.py" report sharelatethenread9
python3 -B "$study/forward32.py" report sharelatethenedit9
```

Use `latefirst9` to start from a slice. Use `sharelatefullforward9`
to add strings, metadata, a map and a bytes field. Each report
includes CPU, elapsed time, p50, p99, instructions, allocation
requests and requested bytes for both implementations.

## How the writer decides

We tested whether checking canonical bytes once would save two
allocations on the first write and still reduce total work when a
handler reads or edits the same message later.

The [previous writer](../packed-mixed-write-20261214/README.md)
needed a vector of decoded values and an encoded buffer on the
first write of an unread field. Prost 0.14.4 already decoded the
values during parsing. Compare whole forwards when the application
pays for both operations.

For a shared, unread run of up to 16 bytes the runtime checks whether
each value would survive an `int32` round trip unchanged. If all
bytes have the high bit clear, each is already a complete integer.
Otherwise a redundant zero terminator or an incorrect sign extension
requires normalization. For example, `ff ff ff ff 0f` represents
`-1` after narrowing and must take ten bytes when written.

The field stores the decision in its existing encoding cache.
An empty encoded vector with retained wire data tells the writer
to use the original payload. A later read can still allocate the
decoded vector. Private windows, inline values, longer runs and
fields decoded before writing keep the regular path. Edits and
merges invalidate the cache. The same storage handles generated
open enums. Custom codecs retain their behavior by default.

The limit bounds the extra scan to one bulk decode window. It
counts payload bytes, excluding the tag and length prefix. Sixteen
copies of 127 fit. Sixteen copies of -1 need 160 bytes. This
threshold is an implementation detail. Do not split a field or
change a schema to reach it.

## How close are we to 3× Prost?

In the [34 timed cases](forward32.py), 22 beat Prost on CPU and
elapsed time on both logical CPUs, 10 trailed it and two were mixed.
The base trailed in 20. **No case reached 3× across both clocks
and CPUs.** This measures generated bindings on one host. Direct
kernel, reflection and end-to-end gRPC results need separate tests.

The following table shows CPU time ratios on CPU 4 / CPU 2. Above
one favors the new runtime. The last column gives the range of four
repeat ratios across both CPUs and both links. Unless specified,
the input is shared and the message contains only the nine IDs above.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| First write | 2.437 / 2.481 | 1.056 / 1.046 | 2.400–2.426 |
| Second write | 0.991 / 0.974 | 2.012 / 1.965 | 0.974–1.011 |
| Parse and forward | 1.200 / 1.214 | 1.182 / 1.139 | 1.198–1.275 |
| Forward, then sum | 1.033 / 1.037 | 1.007 / 1.005 | 1.015–1.079 |
| Forward, append 99 and write | 1.016 / 1.031 | 0.905 / 0.905 | 0.999–1.051 |
| Parse only | 0.987 / 0.999 | 1.334 / 1.352 | 0.965–1.017 |
| Parse and sum | 1.018 / 1.045 | 1.024 / 1.025 | 0.989–1.024 |
| Parse, sum, append 99 and write | 0.944 / 0.994 | 0.885 / 0.922 | 0.974–0.995 |
| Borrowed input, forward | 0.914 / 0.924 | 1.050 / 1.074 | 0.912–0.965 |
| Full message, first write | 2.616 / 2.079 | 1.481 / 1.443 | 1.963–2.075 |
| Full message, forward | 1.095 / 1.091 | 1.193 / 1.204 | 1.060–1.104 |
| Full message, forward and edit | 0.987 / 1.012 | 1.129 / 1.161 | 0.991–1.011 |
| Nine copies of 127, first write | 2.520 / 2.570 | 1.112 / 1.097 | 2.379–2.525 |
| Five copies of 300, first write | 2.533 / 2.600 | 0.767 / 0.747 | 2.538–2.662 |
| Eight IDs then -1, first write | 0.942 / 0.924 | 0.362 / 0.349 | 0.884–0.925 |
| Eight IDs then i32::MAX, first write | 2.460 / 2.463 | 1.028 / 0.982 | 2.400–2.430 |
| Nine IDs then 128, first write | 2.398 / 2.510 | 1.111 / 1.083 | 2.349–2.478 |
| Mixed 26-ID edit | 1.017 / 1.035 | 1.056 / 1.070 | 0.987–1.037 |

### Where this version loses

Four cases were more than 2% slower than the base on both clocks,
both CPUs and both repeat links. [Borrowed forwarding](#try-it-on-saved-data)
took 142 ns of batch CPU time, up from 128–130 ns. Borrowed first
write and borrowed forward followed by a sum also regressed.
The shared first write ending in `-1` took 138–140 ns, up from
128–133 ns. Its 18-byte payload exceeds the cutoff. All four still
use the regular encoder. These losses persist even though their
instruction counts fell. The measurements cannot isolate the cause.

Five copies of 300 illustrate a different gap. The first write
dropped from five allocation requests to one and got more than
2.5× faster than the previous runtime, yet reached only 0.75–0.77×
Prost on CPU. Four of five forward-then-edit cases also trailed
Prost. The full message with a map, strings, metadata and a bytes
field was the exception.

The [four original controls](original/paired.json.gz) use a
separately linked consumer. Full shared forwarding with 16 IDs
reached 1.35–1.38× Prost on CPU and borrowed forwarding 1.28×.
The read and parse with a larger bytes field still trailed at
0.57× and 0.79–0.80× respectively. No original control reached
3×. Check the [broader panel](../packed-short-read-20261214/README.md)
before extrapolating from short forwards.

### CPU time and latency in nanoseconds

Each cell shows median batch CPU / elapsed time per call, then p50 /
p99 for individual calls. Each CPU timed both Prost builds. The
timer itself measured 20 / 50 ns at p50 / p99. Treat small tail
differences cautiously.

| Operation | CPU | Previous pbrs | Updated pbrs | Prost in base | Prost in candidate |
|---|---:|---:|---:|---:|---:|
| First write | 4 | 110.4 / 109.4 / 101 / 822 | 45.0 / 44.0 / 61 / 151 | 47.8 / 46.0 / 60 / 130 | 47.9 / 46.1 / 60 / 130 |
| First write | 2 | 112.4 / 112.1 / 100 / 822 | 44.5 / 44.2 / 70 / 131 | 48.6 / 48.1 / 61 / 140 | 47.6 / 47.0 / 60 / 140 |
| Second write | 4 | 23.4 / 22.4 / 40 / 90 | 23.7 / 22.7 / 40 / 90 | 47.7 / 45.9 / 60 / 140 | 47.8 / 46.1 / 60 / 140 |
| Second write | 2 | 22.6 / 22.4 / 40 / 90 | 24.0 / 23.7 / 40 / 90 | 48.3 / 47.8 / 61 / 140 | 48.7 / 48.1 / 60 / 130 |
| Forward | 4 | 151.0 / 150.2 / 170 / 231 | 128.3 / 127.6 / 140 / 211 | 150.3 / 148.9 / 170 / 321 | 150.1 / 148.6 / 161 / 321 |
| Forward | 2 | 157.7 / 158.7 / 170 / 290 | 131.4 / 131.9 / 140 / 210 | 151.0 / 150.6 / 170 / 321 | 153.6 / 153.2 / 161 / 330 |
| Forward and sum | 4 | 155.7 / 154.9 / 171 / 250 | 153.0 / 152.1 / 170 / 251 | 161.7 / 159.5 / 170 / 291 | 159.7 / 158.2 / 170 / 310 |
| Forward and sum | 2 | 161.9 / 161.5 / 171 / 240 | 154.6 / 154.3 / 170 / 241 | 156.3 / 155.9 / 170 / 300 | 158.8 / 162.4 / 170 / 301 |
| Forward and edit | 4 | 232.7 / 231.6 / 241 / 321 | 228.0 / 227.1 / 231 / 351 | 210.3 / 208.8 / 220 / 350 | 209.4 / 208.1 / 220 / 360 |
| Forward and edit | 2 | 230.0 / 229.7 / 241 / 361 | 224.3 / 225.7 / 231 / 310 | 205.8 / 205.4 / 220 / 340 | 205.7 / 205.3 / 220 / 350 |
| Full message, forward | 4 | 459.6 / 458.6 / 461 / 681 | 418.6 / 417.4 / 421 / 561 | 514.5 / 513.4 / 511 / 732 | 499.4 / 498.0 / 501 / 681 |
| Full message, forward | 2 | 451.4 / 451.7 / 461 / 601 | 414.2 / 414.7 / 421 / 571 | 511.2 / 512.2 / 521 / 721 | 498.8 / 498.6 / 501 / 671 |

Forwarding p99 fell on both CPUs. First-write p99 fell from
822 ns but still exceeded both Prost builds on CPU 4. For a forward
followed by an edit, p99 rose from 321 to 351 ns on CPU 4 and fell
from 361 to 310 ns on CPU 2.

## Where the allocations went

From a shared frame, forwarding nine IDs now requests the output
and two allocations during parsing. Reading or editing after the
first write still materializes the values and saves only one
request overall. Prost requests fewer bytes to parse this case.
The counts below exclude the input, which the caller already owns.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| First write | 3 → 1 | 92 → 12 | 1,384 → 686 | 1 / 12 / 727 |
| Second write | 1 → 1 | 12 → 12 | 276 → 275 | 1 / 12 / 727 |
| Parse and forward | 5 → 3 | 420 → 340 | 2,141 → 1,604 | 4 / 124 / 2,341 |
| Forward, then sum | 5 → 4 | 420 → 404 | 2,214 → 2,089 | 4 / 124 / 2,416 |
| Forward, append 99 and write | 7 → 6 | 449 → 433 | 3,050 → 2,939 | 5 / 137 / 3,142 |
| Borrowed input, forward | 6 → 6 | 452 → 452 | 2,143 → 2,125 | 4 / 124 / 2,336 |
| Full message, first write | 3 → 1 | 147 → 67 | 2,048 → 1,352 | 1 / 67 / 1,678 |
| Full message, forward | 11 → 9 | 1,414 → 1,334 | 6,096 → 5,561 | 13 / 543 / 7,319 |
| Nine copies of 127, first write | 3 → 1 | 84 → 11 | 1,317 → 503 | 1 / 11 / 714 |
| Five copies of 300, first write | 5 → 1 | 84 → 12 | 1,759 → 665 | 1 / 12 / 599 |
| Eight IDs then -1, first write | 4 → 4 | 134 → 134 | 1,807 → 1,804 | 1 / 20 / 804 |
| Eight IDs then i32::MAX, first write | 3 → 1 | 95 → 15 | 1,474 → 732 | 1 / 15 / 761 |
| Nine IDs then 128, first write | 3 → 1 | 93 → 13 | 1,419 → 708 | 1 / 13 / 774 |

Compare instruction flamegraphs for the [first write before](old/sharelatefirst9.svg)
and [after](new/sharelatefirst9.svg), [forward before](old/sharelateforward9.svg)
and [after](new/sharelateforward9.svg), or [forward and edit before](old/sharelatethenedit9.svg)
and [after](new/sharelatethenedit9.svg).

The [dev-loop rule](../../plan/world-class/README.md#worker-protocol)
requires at least a 2% reduction in instructions or allocation
requests on the target. The [work report](../packed-field-group-20261214/report.py)
holds a change if any pbrs case adds over 1% in instructions,
requests or cumulative requested bytes. Across 34 timed cases,
432 additional work controls and the four original controls,
80 reduced instructions by at least 2%, 78 saved requests and
76 did both. None increased any of the three metrics. Cases in
different consumers can overlap.

Compare the [before](old/work.json.gz) and [after](new/work.json.gz)
records with the [previous](controls/old/work.json.gz) and
[updated](controls/new/work.json.gz) work controls. Roll back if
forwarding changes accepted bytes or error behavior, reuses stale
output after a mutation, or fails the work limit on a replay.
Recheck borrowed and longer payloads against your own traffic
before deploying. Their timing regressions remain open.

```sh
study=docs/evidence/packed-forward-int32-20261214
python3 -B "$study/forward32.py" report --all
python3 -B "$study/forward32.py" recheck
python3 -B "$study/forward32.py" controls report --work
python3 -B "$study/forward32.py" original report --all
python3 -B "$study/forward32.py" original recheck
```

## Next experiment

Investigate the fallback for private and longer payloads before
expanding the 16-byte limit. Compare preparing decoded values before
initializing the encoding cache with the current nested initialization.
Guard the four consistent timing losses above plus the second write,
a shared forward followed by an edit, and a 15-ID read. Include
15-, 16- and 17-byte runs, a final negative, overlong and narrowed
values, shared and borrowed inputs. Retain both repeat links and
check the full work panel. Hold changes that lose the short shared
benefit, change normalization or add a measurable regression.

### What the discarded versions tell us

An early attempt repaired individual wire values without retaining
their decoded form. The [existing storage test](../../../tests/repeated_storage.rs)
caught a new allocation when editing a previously serialized overlong
one. For inputs that require normalization, keep decoded values ready
for a later edit.

The [wide integer lookup](held/second.patch) added 15 instructions
to the second write and exceeded the read limit at 15 IDs. The
[cache-first version](held/third.patch) fixed the shared second
write but went from 276 to 280 instructions with borrowed input.
[Using decoded values after a read](held/fourth.patch) brought the
15-ID read back within budget. [Moving the entire lookup](held/fifth.patch)
missed six controls. [Moving just the slice retrieval](held/sixth.patch)
missed three. [Inlining the window accessor](held/inline.patch)
missed eight.

The [private-copy version](held/owned.patch) passed its 92-case
screen but exceeded the limit in five of the 466 main and control
cases. Borrowed forward then read or edit added 3.61% and 3.34%
instructions. Three mixed reads added 8.52–10.61% despite unchanged
allocation totals. The harness also exercises writes before the
measured reads. These results alone do not identify the cause.
All five now feature in the 102-case screen. The full work report
checks them regardless of whether you run that screen.

Replay the [screening results](held/check.py) with
`python3 -B docs/evidence/packed-forward-int32-20261214/held/check.py`.
The first screen includes 85 cases. The next five add seven checks for
second and repeated writes. Each patch applies to the original
base. For `inline.patch`, also copy the trial’s `src/lazy.rs`
to `src/src/lazy.rs` in the scratch directory before building
`new`. To build a discarded version from the repository root,
use a temporary Git index and pass `"$trial"` as the revision in
the comparison below.

```bash
trial=$(
    set -e
    scratch=$(mktemp -d)
    export GIT_INDEX_FILE="$scratch/index"
    git read-tree 1ec3ec9573b93359e83872e145af91a36ce27bce
    git apply --cached docs/evidence/packed-forward-int32-20261214/held/third.patch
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
study="$PWD/docs/evidence/packed-forward-int32-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 822ca1fd1357eb13bfc14598c62db1897dc41471
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/forward32.py" controls report --results controls --work
    python3 -B "$study/forward32.py" report --results . --work
    (
        cd original
        python3 -B "$study/forward32.py" original report --results . --work
        python3 -B "$study/forward32.py" original collect --cpus 4 2
        python3 -B "$study/forward32.py" original recheck --cpus 4 2
    )
    python3 -B "$study/forward32.py" collect --cpus 4 2
    python3 -B "$study/forward32.py" recheck --cpus 4 2
    python3 -B "$study/forward32.py" report --results . sharelatefirst9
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
includes parsing, writing and dropping. The [two later operations](after.rs.inc)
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
include reallocations. Peak memory requires a separate measurement.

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
The [two new examples](examples.py) also round trip through Google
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
tests passed on 1.100.0 (398) and 1.85.0 (349). All 30 storage tests
without default features and 13 compatibility tests passed, including
the isolated offline consumer. Clippy, Cargo Deny, rustdoc and the
embedded `alloc-only` compile check passed. This run excludes embedded
execution, Miri, fuzzing, human guide testing and release qualification.
