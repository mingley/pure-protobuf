# Dynamic JSON reads without a root map

A fresh read of `{"responseSize":7}` took **210 ns at p50**, down from
260–270 ns, and made four allocation requests instead of five. prost-reflect
needed 170 ns and two requests. Across the matched inputs pbrs improved its
own median every time. Tail latency was less consistent.

Dev-loop · December 15, 2026 · [Base `15551cf`](https://github.com/mingley/pure-protobuf/commit/15551cf3394db48dffe026c3edd0dd792196fb39) · [Reader `a999961`](https://github.com/mingley/pure-protobuf/commit/a999961defecb36ae6d34fa96118b65e28a7fca1) · [Reproduce](#reproduce-the-comparison)

## Complete reads

Each call starts with a JSON string and a warm descriptor pool, builds
an owned dynamic message and drops it. Times are nanoseconds per read.
Ranges cover two builds and two CPU placements.

| Input | Reader | CPU | p50 | p99 | Instructions | Requests | Bytes requested |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One integer | Base | 270–314 | 260–270 | 311–396 | 3,221 | 5 | 1,333 |
| One integer | Final | 236–265 | 210 | 246–356 | 2,937 | 4 | 701 |
| One integer | prost-reflect | 167–216 | 170 | 181–240 | 1,959 | 2 | 684 |
| Nested integer | Base | 438–544 | 410 | 551–646 | 5,189 | 8 | 2,643 |
| Nested integer | Final | 415–426 | 361 | 416–641 | 4,924 | 7 | 2,011 |
| Nested integer | prost-reflect | 308–355 | 300–306 | 326–466 | 3,583 | 4 | 1,362 |
| One known, 16 ignored | Base | 4,057–4,791 | 3,460–3,500 | 6,710–19,368 | 49,077 | 55 | 3,109 |
| One known, 16 ignored | Final | 3,727–4,004 | 3,194–3,214 | 5,758–23,315 | 47,162 | 55 | 2,053 |
| One known, 16 ignored | prost-reflect | 1,367–1,584 | 1,242–1,256 | 1,982–2,133 | 18,178–18,203 | 18 | 828 |
| 16 known, ascending | Base | 4,075–4,285 | 3,545–3,576 | 6,826–21,898 | 48,049 | 57 | 4,838 |
| 16 known, ascending | Final | 3,337–3,499 | 2,654–2,699 | 5,208–6,595 | 37,866 | 54 | 2,846 |
| 16 known, ascending | prost-reflect | 2,947–3,667 | 2,539–2,549 | 3,666–10,166 | 28,538–28,593 | 19 | 2,303 |
| 16 known, descending | Base | 4,337–4,851 | 3,681–3,706 | 13,731–19,054 | 45,972 | 57 | 4,838 |
| 16 known, descending | Final | 3,230–3,378 | 2,664–2,709 | 5,158–6,414 | 37,812 | 54 | 2,846 |
| 16 known, descending | prost-reflect | 2,880–3,880 | 2,574–2,594 | 4,482–4,692 | 28,477–28,532 | 19 | 2,303 |

The public APIs agreed on the serialized bytes for 33 of 46 inputs.
Three shared errors and [ten different outcomes](../reflection-json-names/README.md#which-inputs-agree)
are excluded from peer timings. Validation rules differ even when the
outputs match, particularly for duplicates.

| Lower cost on 132 matched summaries | CPU | p50 | p99 |
| --- | ---: | ---: | ---: |
| New pbrs vs previous pbrs | 130 | 132 | 111 |
| New pbrs vs prost-reflect 0.16.5 | 6 | 3 | 10 |
| prost-reflect vs new pbrs | 126 | 127 | 122 |

Two p50 comparisons with prost-reflect tied. The three p50 wins were
0.5–1 ns on the same declared field name. These results leave a large gap
on inputs with ignored keys.

## Timing checks

With 16 known fields, p50 fell 24.0–27.8% across both orders. With one
known and 16 ignored numbers, p50 fell 7.2–8.7% while p99 ranged from
69.9% lower to 247.4% higher. Overall, p99 increased in 21 of 132
comparisons with the previous reader.

Only two metrics rose by over 1% in all four runs, both in the standalone
parser. The [eight-block recheck](recheck.json.gz) rotated inputs on each
CPU. The CPU increase on `parse.google-json` disappeared. The p99 change
on `parse.nested` split between −33.2% and +39.4%.

In [24 more blocks per CPU](paired.json.gz), we ran the base twice alongside
the new reader. On the 17-key request, the median paired p99 change was
−15.3% and −36.8%. Repeating the same base against itself gave −15.0% and
+5.8%. For `parse.nested` the candidate changes were +1.2% and −4.0%.
For `parse.google-json` they were −1.4% and +0.1% on CPU. These runs
do not establish a reliable tail improvement.

## Instruction and allocation checks

All 26 [target inputs](results.py) cleared the 2% threshold for
instructions or allocation requests. No instruction, request or byte
count rose more than 1% across 46 complete reads, 46 standalone parses
and seven name lookups. The [pre-edit counters](baseline.json.gz)
matched the [previous measurements](../reflection-json-seen/README.md).
Reading 16 known fields took 17.7–21.2% fewer instructions.
Standalone parsing changed by at most 0.32% and lookup counts were
unchanged. The 2% and 1% checks apply to counters. Timing results are
reported separately.

## Why the result changed

The [previous reader](../reflection-json-seen/README.md) built a JSON map
and then walked it to fill the message. The hypothesis was that decoding
each field from the input would save work even when every value is kept.
On a one-integer request the map alone accounted for 632 bytes. The new
[reader](../../../src/json.rs) still builds each field value and uses the same
decoder for nested objects, maps and arrays. Well-known types, including
`Empty`, retain their original dispatch.

The reader checks literal duplicates before resolving adjacent names.
It holds at most one ordinary child while checking the next known name
for an alias. A field number counts even if the value is null, an empty
collection or an ignored enum. It buffers `oneof` members in the same
JSON map type as the nested decoder, so the two paths agree under both
sorted and insertion order. Unknown keys need their own duplicate check.
Their values still go through the recursive parser.

Five [exploratory counter runs](trials.json.gz) on CPU 4 explain the design.
Each records the source digest and the same 92 read and parse counters.
Only the final implementation has a committed source and peer timings.

| Attempt | Limiting case | Extra instructions |
| --- | --- | ---: |
| Borrow root keys and immediately decode each child | Literal duplicate | 90.27% |
| Share the borrowed key reader with `json::parse` | Standalone parse of a null field | 7.03% |
| Own the key and look ahead for literal duplicates | Two spellings of the same child | 1.08% and 40 extra bytes |
| Borrow keys from a byte slice | Unknown nested object | 1.73% |
| Delay decoding until the next resolved name | Literal duplicate | 24.88% |

## Where work remains

The [before](before.svg) and [after](after.svg) Callgrind profiles cover
one integer and 16 ignored numbers. In the first profile, building the
JSON tree accounted for 45.8% of batch instructions, including 15.2%
for the map insertion path. In the second, tracking the ignored names
in a set takes 13.5% and `field_by_name` takes 42.0%. These are inclusive
shares of the corresponding batch. The request still needs **55 allocations
against 18** for prost-reflect. PK-16b tracks validating ignored values
without materializing each subtree. Duplicate checks inside ignored
objects must still run.

## Reproduce the comparison

Replay either build from the repository root with Python 3.10 or later.
Use `--csv` for all 462 rows per build, including parser and lookup controls.

```sh
d=docs/evidence/reflection-json-root
python3 -B "$d/results.py"
python3 -B "$d/results.py" --repeat
python3 -B "$d/results.py" --csv
python3 -B "$d/results.py" --repeat --csv
python3 -B "$d/recheck.py"
python3 -B "$d/timings.py"
python3 -B "$d/test_results.py"
```

The [first build](data.json.gz) and [clean rebuild](repeat.json.gz) used
a shared Linux AMD EPYC 9V74 host with a four-CPU quota, Rust 1.100.0,
protoc 35.1, Valgrind 3.24 and `taskset` on logical CPUs 4 and 3.
With both commits available locally, run the [build script](build.sh)
in a fresh directory.

```sh
work=$(mktemp -d)
bash "$d/build.sh" "$work/study"
python3 -B "$d/recheck.py" --capture "$work/study"
python3 -B "$d/timings.py" --capture "$work/study"
```

The [consumer](../reflection-json-names/json.rs) keeps the pbrs and
prost-reflect dependency graphs separate. It runs all six orders of the
three binaries on each CPU, alternating input order. Blocks time 16,384
fresh reads plus 2,048 individual samples for latency. The tables use
medians across six blocks. Instructions and allocator requests come from
separate runs of 256 reads. [Measurement details](../reflection-json-names/README.md#reproduce)

## Compatibility and rollback

The [regression tests](../../../tests/json_nested_descriptors.rs) cover
oneof ordering, escaped and nonadjacent duplicates, aliases, partial
messages, ignored values, sparse extensions, recursion depth, exact
64-bit integers and trailing input. Both JSON map orders passed all
14 tests and agreed on all 46 expected outcomes. After the build above,
run `bash "$d/ordered.sh" "$work/study"` to repeat the
[insertion-order check](ordered.sh) in an isolated consumer.

The [runtime checks](../reflection-json-entry/README.md#compatibility-and-rollback)
passed 400 focused tests and 274 JSON-only tests on each of Rust 1.85.0
and 1.100.0. [Google v35.1](conformance.json) passed 5,631 binary and JSON
cases and 909 text cases on both required runs and the recommended run,
with zero skips. The runner covers through Edition 2023.

Revert the reader if a supported outcome changes, a target loses its
2% improvement in instructions or requests, or any matched counter
regresses by more than 1% on a clean rebuild.
