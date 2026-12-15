# Looking up a missing field by name

`MessageDescriptor::field_by_name("__unknown__")` now makes **zero allocator
requests**, down from two requests for 22 bytes. On the Channelz schema this
took **30–31 ns of CPU**, down from 71–89 ns. For repeated access to a known
field, [resolve its number once](../../guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors).

Dev-loop · December 15, 2026 · [Base `c4f80cc`](https://github.com/mingley/pure-protobuf/commit/c4f80cc23d9b12bcce4544ee972e0626a6f03dcd) · [Runtime `6adfc05`](https://github.com/mingley/pure-protobuf/commit/6adfc05243f5911064ed3a1c2c855cdfe53c4dfc) · A12 reflection and A13 allocations

## What changed?

The [lookup](../../../src/dynamic.rs) checks the protobuf name, then the JSON
name. Previously, if both missed, it lowercased the name, tried again, and
repeated that work on the last segment. An unqualified name was its own last
segment.

We expected skipping duplicate searches to reduce work on lowercase misses.
The fallback now lowercases only when the input has an uppercase ASCII byte.
For a qualified name it reuses that string to check the short form. The
lowercase full name still takes priority over either short form. An alias pointing to a
removed field still takes precedence and returns no result.

## Results for a lowercase miss

Each pair is **before → after**. Ranges span the median from each of two
CPU placements and two independent builds. The same 11-byte key missed
on every message type. The [schemas](../reflection-field-maps/README.md)
include both the nine-file Google subset and the full bundle.

| Schema | Instructions | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: | ---: |
| Channelz | 1,032 → 414 | 71–89 → 30–31 | 90 → 50 | 111–126 → 60–66 |
| gRPC test | 996 → 401 | 63–75 → 26–29 | 80 → 40 | 91–130 → 51–61 |
| Google proto2 and proto3 | 1,017 → 406 | 75–93 → 32–37 | 90 → 50 | 190–191 → 90 |
| Full Google bundle | 1,020 → 408 | 77–86 → 33–45 | 90 → 50 | 201–226 → 100–106 |

Across nine inputs, two CPUs and two builds, CPU, p50 and p99 all fell in
36 of 36 comparisons of this miss. The [original profile](before/missing.svg)
shows 966,656 of 4,225,892 instructions under allocator and deallocator calls
on Channelz. Both disappear from the [new profile](after/missing.svg).
The separate allocator run verifies the request count.

## Where it still loses

A successful uppercase lookup still creates one lowercase string. `READ_2`
used 4–10% more CPU in paired runs. The bracketed `[SAMPLE.READ_3]`
used 2–28% more. A failed `NOT_PRESENT` dropped from two requests to one.
An exact short-name hit for `other.read_3` went from one to zero.

Some successful reads also took more CPU across all four placements and
build combinations. On the full Google bundle, aliases went from 34–37
to 35–45 ns and JSON names used 2–13% more CPU. On the nine-file subset,
numeric lookups used 2–13% more CPU with unchanged instruction counts.
Across all successful real-schema hits, 36 of 64 paired CPU results improved
and 28 regressed. The [out-of-line trial](out-of-line.json.gz) added
`#[inline(never)]` to `field_name_fallback`. Its uppercase and qualified
uppercase lookups used 4.93% and 3.51% more instructions than the original,
so the attribute stayed out.

The unchanged binary parser is a control. All 20 cases kept the same
allocation counts and requested bytes. CPU improved in 90 of 160 parse
comparisons and regressed in 70. Single-reader scalar reads on the first
descriptor used 4–17% more CPU in all four comparisons. The largest p99
increase was 3.80× on the first fixed-width read in one run. The measured
lookup improvement establishes no general speedup for binary, JSON or text
decoding. Measure whole-message JSON with unknown keys next.

## Replay the comparison

From the repository root, use Python 3.10 or newer with assertions enabled.
The reports need only the standard library. Each CSV includes all 476 rows
of one build, including the losses.

```sh
ev=docs/evidence/reflection-name-misses
python3 -B "$ev/results.py"
python3 -B "$ev/results.py" --folder "$ev/rebuild"
python3 -B "$ev/test_results.py"
tables=$(mktemp -d)
python3 -B "$ev/results.py" --csv > "$tables/first.csv"
python3 -B "$ev/results.py" --folder "$ev/rebuild" --csv > "$tables/rebuild.csv"
echo "$tables"
```

To build fresh consumers, use Linux with CPUs 0–4 available, both source
commits in the checkout, Rust 1.100, protoc 35.1 and Valgrind 3.24.

```sh
ev=docs/evidence/reflection-name-misses
work=$(mktemp -d)
bash "$ev/build.sh" "$work/run"
```

The [driver](capture.py) uses the 49 [field-map controls](../reflection-field-maps/index.rs)
and [ten extra cases](extra.rs) with the same owned inputs and lookup order
checks. The [before](before/costs.json.gz) and [after](after/costs.json.gz)
records pin the source, binaries and input hashes. Each [timing capture](timing.json.gz)
uses eight blocks per CPU with each side starting four times. We ran on an
AMD EPYC 9V74 with a four-CPU quota. The first CPU 4 and CPUs 1–4 series
recorded 15,795 µs of cgroup throttling. The other three series recorded zero.

- Lookups use 65,536 operations on the process CPU clock. Single-call
  p50 and p99 include timer overhead on 4,096 separate samples. Callgrind
  and allocator counters use separate batches of 4,096.
- The [mixed parse consumer](../reflection-short-read/mixed.rs) checks owned
  output against protoc before timing one and four readers. Its prost-reflect
  0.16.5 control shares the baseline process setup. The CSV repeats single-reader
  instruction and allocation costs for both worker counts.

## Checks and rollback

The [dev-loop rule](../../plan/world-class/README.md#scoreboard) uses instructions
and allocations as primary measures here. Both builds matched on all lookup
counts. Instructions fell on 40 of 59 cases, stayed equal on 17 and rose
on two. The largest increase was one instruction on the one-field protobuf
name hit (+0.69%). The largest parse increase was 0.014% in one build.
Revert or revise the change if a target misses the 2% reduction, a primary
measure regresses by more than 1%, or lookup semantics change.

The [public tests](../../../tests/dynamic.rs) cover qualified extensions
with identical short names, group aliases, mutation, Unicode, empty names
and stale keys. The [Google v35.1 runner](conformance.json) passed
5,631 binary and JSON cases and 909 text cases on each of three passes
through Edition 2023 with no skips. This change adds no unsafe code and leaves the transport unchanged.

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge
cargo +1.85.0 test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic --test dynamic_required_merge
cargo test --locked -p pbrs --test generated_json --test generated_text --test json_text_ext --test json_nested_descriptors
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
./scripts/conformance.sh
```
