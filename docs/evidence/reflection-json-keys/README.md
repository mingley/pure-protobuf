# Why the JSON reader still owns field names

**Held after rechecks.** Borrowing unescaped names saved 17 allocation
requests on a message with 16 ignored fields. An escaped, known field
took more CPU in two independent builds. The production reader keeps the
original implementation and the additional parser tests.

[Base `d42169f`](https://github.com/mingley/pure-protobuf/commit/d42169f4647127eea87e0ec180610470aba4e222) · [Trial `6072cbd`](https://github.com/mingley/pure-protobuf/commit/6072cbd336046387f2b99624c5a7b685e3834e75) · [Retained reader `52815aa`](https://github.com/mingley/pure-protobuf/commit/52815aae7570c9f3fcdf9d980eb37c1eccb2cd37) · December 16, 2026

## Complete dynamic reads

Each operation builds and drops an owned message from JSON with a warm
descriptor pool. The first build recorded these medians across all six
orders of the three readers. Times are nanoseconds per operation.

| Input | Reader | CPU | p50 | p99 | Instructions | Requests | Bytes requested |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Known integer | Retained | 209 | 215 | 315 | 2,955 | 4 | 701 |
| Known integer | Trial | 207 | 200 | 256 | 2,790 | 3 | 689 |
| Known integer | prost-reflect | 163 | 170 | 186 | 1,959 | 2 | 684 |
| 16 ignored integers | Retained | 2,858 | 2,729 | 3,335 | 42,324 | 39 | 2,037 |
| 16 ignored integers | Trial | 2,344 | 2,253 | 3,846 | 38,022 | 22 | 1,881 |
| 16 ignored integers | prost-reflect | 1,266 | 1,242 | 1,357 | 18,128 | 18 | 828 |
| Same keys escaped | Retained | 2,965 | 2,850 | 4,242 | 45,418 | 41 | 2,061 |
| Same keys escaped | Trial | 2,803 | 2,734 | 3,175 | 45,092 | 41 | 2,061 |
| Same keys escaped | prost-reflect | 1,611 | 1,512 | 2,213 | 21,964 | 20 | 852 |
| Ignored object | Retained | 636 | 631 | 711 | 9,072 | 14 | 1,034 |
| Ignored object | Trial | 535 | 531 | 576 | 7,737 | 6 | 1,001 |
| Ignored object | prost-reflect | 336 | 331 | 366 | 4,650 | 4 | 699 |

[Before profile](before.svg) · [Trial profile](after.svg) · [Data](data.json.gz) · [Second build](repeat/data.json.gz) · [Conformance on the trial](conformance.json) · [Conformance on the retained reader](retained-conformance.json)

The trial borrows through the map visitor and preserves ownership for
escaped names and the ordered oneof buffer. All 89 native outcomes matched.
76 inputs had the same successful output with prost-reflect 0.16.5.
Other outcomes were excluded from peer timings. On the 16-unknown input,
`field_by_name` still accounts for about half the instructions. The seven
lookup controls kept identical instruction counts. None of the 178 native
read and standalone parser controls used more memory or exceeded the 1%
instruction limit. The counters alone missed a regression.

## Rechecks

The full passes on a shared host experienced cgroup throttling. The
[first](recheck.json.gz) and [second](repeat/recheck.json.gz) rechecks
ran the original binary twice alongside the new one. We then rotated
18 inputs through 18 balanced triplets on [CPU 0](controls.json.gz)
and [CPU 3](repeat/controls.json.gz). Neither focused pass was throttled.

* `many` used 16.3% and 13.7% less CPU. The p99 increase in the first
  table reversed in these passes.
* `FieldNameEscaped`, a single known integer with a Unicode escape
  in its name, cost **3.2% and 3.6% more CPU**. The median changes
  between identical baseline runs were +0.5% and −0.4%. Its p50 held.
* Standalone `parse.FieldNameEscaped` p99 rose 9.5% and 2.3%.
  Standalone `parse.one` p99 also rose. Tail measurements varied
  between identical binaries. A future optimization should keep
  both the independent parser and complete reads in its controls.

## Reproduce

Use Linux, the [PK-16b tools](../reflection-json-ignored/README.md#reproduce-the-results)
and two fresh directories. Run the capture once per directory. The
`--ordered` check reruns the public tests and output checks with
`serde_json/preserve_order`. The report also works offline against
the checked-in files with no argument or with `"$d/repeat"`.

```sh
d=docs/evidence/reflection-json-keys
out=$(mktemp -d)/reader
CPU=0 bash "$d/replay.sh" "$out"
bash "$d/replay.sh" "$out" --ordered
python3 -B "$d/controls.py" "$out" 0
python3 -B "$d/report.py" "$out" --csv
python3 -B "$d/report.py" "$d/repeat"
```
