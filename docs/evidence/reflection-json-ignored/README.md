# Reading JSON with unknown fields

Ignoring an object now takes 14 allocation requests, down from 23.
Median time fell from about 1,025 ns to 591 ns. prost-reflect still
leads at 331–341 ns. [See the tradeoffs](#timing-checks).

Dev-loop · December 15, 2026 · [Base `901a862`](https://github.com/mingley/pure-protobuf/commit/901a86211b382166135144f14c98df543fc90b1a) · [Reader `55d06dc`](https://github.com/mingley/pure-protobuf/commit/55d06dcd4962f97236fef822f5d53ac0457a00cc) · [Reproduce](#reproduce-the-results)

## Complete reads

Each reader starts with a JSON string and a warm descriptor pool, builds a
fresh owned message and drops it. Times are nanoseconds per read. Ranges
span two builds on two CPU placements. The first four examples place the
ignored values after the known integer `responseSize`.

| Input | Reader | CPU | p50 | p99 | Instructions | Requests | Bytes requested |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One ignored integer | Base | 405–653 | 376–390 | 431–736 | 5,324 | 8 | 1,005 |
| One ignored integer | Final | 352–533 | 320 | 376–631 | 4,767 | 6 | 724 |
| One ignored integer | prost-reflect | 320–396 | 231–246 | 251–380 | 2,953–2,978 | 3 | 691 |
| 16 ignored integers | Base | 4,051–5,772 | 3,210–3,235 | 5,238–40,531 | 47,098 | 55 | 2,053 |
| 16 ignored integers | Final | 3,500–4,766 | 2,534–2,554 | 5,308–15,083 | 41,950 | 39 | 2,037 |
| 16 ignored integers | prost-reflect | 1,585–2,358 | 1,242–1,322 | 1,547–2,253 | 18,128–18,253 | 18 | 828 |
| Ignored array | Base | 1,318–1,539 | 927–932 | 1,578–2,053 | 12,499 | 23 | 2,032 |
| Ignored array | Final | 589–907 | 521 | 636–1,102 | 8,065 | 13 | 848 |
| Ignored array | prost-reflect | 363–515 | 271–286 | 311–556 | 3,739–3,764 | 3 | 691 |
| Ignored object | Base | 1,310–1,825 | 1,022–1,027 | 1,768–2,308 | 12,652 | 23 | 3,694 |
| Ignored object | Final | 766–1,088 | 591 | 972–1,176 | 8,923 | 14 | 1,034 |
| Ignored object | prost-reflect | 399–563 | 331–341 | 460–601 | 4,652–4,677 | 4 | 699 |
| Ignored key inside a known child | Base | 578–876 | 496–501 | 591–1,062 | 6,593 | 10 | 2,035 |
| Ignored key inside a known child | Final | 614–875 | 481–486 | 816–966 | 6,593 | 10 | 2,035 |
| Ignored key inside a known child | prost-reflect | 420–653 | 361–376 | 446–601 | 4,609 | 5 | 1,369 |

## Timing checks

Of 62 inputs, 49 produced matching successful results with prost-reflect
0.16.5. The comparisons exclude [ten different outcomes](../reflection-json-names/README.md#which-inputs-agree)
and three shared errors. An equal result on a valid message does not
imply equal validation. For example, pbrs checks duplicate names even
inside an ignored object.

For each group, count each input once per build and CPU placement.
The following counts give lower cost / tie / higher cost for pbrs at
`55d06dc`. The first group consists of messages with ignored root fields.
The controls include strict reads and messages with only known keys.

| Inputs | Comparison | CPU | p50 | p99 | Allocation requests |
| --- | --- | ---: | ---: | ---: | ---: |
| 27 targeted | Base | 96 / 0 / 12 | 104 / 2 / 2 | 82 / 1 / 25 | 108 / 0 / 0 |
| 27 targeted | prost-reflect | 3 / 0 / 105 | 0 / 0 / 108 | 1 / 0 / 107 | 0 / 0 / 108 |
| 22 controls | Base | 47 / 0 / 41 | 35 / 20 / 33 | 37 / 1 / 50 | 0 / 88 / 0 |
| 22 controls | prost-reflect | 16 / 0 / 72 | 7 / 1 / 80 | 9 / 1 / 78 | 0 / 8 / 80 |

Both p50 losses on targeted inputs were for a large number after the
known key on CPU 3, up to 0.9% slower. A large number before the key had
5.4–18.4% higher p99 in all four comparisons. This did not recur in the
[eight-block rotation](recheck.json.gz). Neither CPU reported throttling.

With unknown fields allowed, a message containing just the known integer
took 220 ns at p50, up from 210–211 ns. That loss persisted in the
[24-block check](paired.json.gz) on both CPUs, up 4.8% with an unchanged
repeated baseline. In that check, 16 ignored integers took 21.7–21.9%
less time at p50. Standalone parsing of that input took 2.3–2.5% less.
Timing on this shared host varied widely, especially at p99. Use the
instruction and allocation counts to identify work saved.

## Which allocations disappeared?

The [reader](../../../src/json.rs) resolves a key before reading its value
when the caller allows unknown fields. For an unknown key at the root of an
ordinary message, it visits the value without building a JSON tree.
It keeps decoded names separately for each object. The first name needs no set allocation. Two objects in an array
can each contain `"x"`. Having both `"x"` and `"\u0078"` in one object
still fails.

The visitor uses the same deserializer, recursion limit and
arbitrary-precision number checks as the regular parser. Number parsing
and string unescaping can still allocate. Reading the same
unknown key inside a **known child** still builds the child's JSON tree
and takes ten requests. The generated Person reader, well-known types and
`json::parse` still build trees.

For one integer plus 16 ignored numbers, the [before](before.svg) and
[after](after.svg) Callgrind profiles put name lookup at 19,720 and
19,719 instructions per read. Its share rose from 41.9% to 47.0% as the
rest of the read became cheaper. The new visitor accounts for 13.7% of
the batch. These are inclusive instruction counts. Saving 16 requests
on this input saves just 16 requested bytes. Each key is still owned.
PK-16c tracks the cost of copying unescaped keys.

## Why the parser loop changed

The [first reader](trial/data.json.gz) saved work on unknown values,
but `json::parse` took 25.8–26.1% longer at p50 on the 17-key request
in its first build. This varied by build. In the [paired recheck](trial/paired.json.gz)
on the rebuild it took 2.7–3.2% less time. Smaller increases on the
two-key and child parses persisted in both placements.

The [loop comparison](trial/loop.json.gz) used 28 inputs selected for
these regressions and related controls. It rotated input order across
four blocks on each CPU. Reading the key and value separately lowered
median p50 by more than 1% on 20 of 28 parser cases per CPU versus the
first version. This subset informed the implementation choice. The main
results use all 62 inputs. The [replay tests](test_results.py) match
the three executable hashes to the archived runs and check the counts.
In this diagnostic file, `before` is the base, `after` is the first
reader and `fourth` is the final reader.

## What we checked

The [pre-edit capture](baseline.json.gz) extends the [previous 46 inputs](../reflection-json-root/README.md)
with [16 controls](controls.txt) that place an ignored field before or
after a known one. The older inputs kept their request and byte counts.
Instruction counts changed by at most 0.64% when the corpus grew.
Both revisions used the same expanded corpus in this comparison.

The [first two attempts](trials.json.gz) record exploratory counters and
source digests. Dropping values alone missed the 2% threshold on nulls,
booleans and large integers in both orders. Sharing the single-entry
duplicate tracker fixed those six cases, but `{}` then used 3.55% more
instructions. Returning early on an empty object reduced its instruction
count 28.8% from baseline.

The final reader cleared the 2% improvement threshold for instructions
or requests on all 27 targeted inputs. The 1% regression limit applies
to instructions, requests and requested bytes on 62 complete reads,
62 standalone parses and seven field lookups. Revert or revise the
change if a supported outcome changes or a matched rebuild fails these
checks. Timings are tracked separately.

## Reproduce the results

From the repository root with Python 3.10 or later, compare both builds
by input category or print 622 rows per build with all measurements.
Add `--trial` to the Python reporting commands to replay
[`e6aff88`](https://github.com/mingley/pure-protobuf/commit/e6aff8836218cd2b8666b7bb02f43bc06b121b43).
`--summary` counts lower costs, ties and higher costs against each
baseline. The `ignored` rows are the 27 targeted inputs. The `other`
rows are the remaining 22 shared successes.

```sh
d=docs/evidence/reflection-json-ignored
python3 -B "$d/results.py" --summary
python3 -B "$d/results.py" --trial --summary
python3 -B "$d/results.py" --csv
python3 -B "$d/results.py" --repeat --csv
python3 -B "$d/recheck.py"
python3 -B "$d/timings.py"
python3 -B "$d/test_results.py"
```

The [first run](data.json.gz) and [clean rebuild](repeat.json.gz) used a
shared Linux AMD EPYC 9V74 with a four-CPU quota. Each placement ran all
six orders of the three binaries, alternating input direction. Each block
timed 16,384 fresh reads for CPU and elapsed time and 2,048 individual
reads for p50 and p99. Callgrind and allocator measurements used 256
operations separately. [Consumer and dependencies](../reflection-json-names/README.md#reproduce)

With both commits available locally, Rust 1.100.0, protoc 35.1,
Valgrind 3.24 and `taskset` on logical CPUs 4 and 3, run the
[locked consumer](build.sh) in a fresh directory. The last command
enables `serde_json/preserve_order` in an isolated copy.

```sh
work=$(mktemp -d)
bash "$d/build.sh" "$work/study"
python3 -B "$d/recheck.py" --capture "$work/study"
python3 -B "$d/timings.py" --capture "$work/study"
bash "$d/build.sh" "$work/study" --ordered
```

Both map orders matched all 62 expected outcomes and passed 15 tests.
The [public tests](../../../tests/json_nested_descriptors.rs) include
invalid string escapes, surrogate pairs, repeated keys at different
depths, large numbers, literal number markers and trailing input.
The [runtime checks](../reflection-json-entry/README.md#compatibility-and-rollback)
passed 401 focused tests, including generated consumers, and 275
JSON-only tests each on Rust 1.85.0 and 1.100.0. On both required runs
and the recommended run, [Google v35.1](conformance.json) passed 5,631
binary and JSON cases plus 909 text cases without skips. The pinned
runner covers through Edition 2023.
