# Does reserving one slot help when a clone grows?

**Held · PK-14w · December 16, 2026.** Appending to a decoded SX Large
clone and serializing it took 5.88% fewer instructions on shared input.
Cloning without appending took 1.14% more, and the small uint64 controls
regressed by 3.52–7.57%. The library keeps its existing clone behavior.

[Baseline 68f5d1d](https://github.com/mingley/pure-protobuf/tree/68f5d1dff7089af1420d09d2d75898e9cdf4207a) · [Previous experiment](../sx-packed-copy/README.md) · [SX results](../../benchmarks/README.md#sx-workloads)

## What the first append costs

The [trial](clone.patch) preserves room for one more value when cloning a
nonempty decoded vector that already has spare capacity. It keeps the wire
owner, independent values and fresh output cache. Empty fields, unread
messages and full vectors get no extra space.

The [same generated driver](../sx-packed-copy/probe.patch) appends 42 to
each record's `counts` list and serializes the copy. Of 1,000 vectors,
600 avoided a call to `realloc`. On shared input this cut the allocator's
inclusive instructions from 355,197 to 138,404 per operation. The
[caller counts](growth.csv) record each request. A reallocation may
grow the buffer in place. The trial still copies each decoded vector once.

| SX Large, shared input | pbrs requests / bytes | Trial requests / bytes | Prost requests / bytes |
| --- | ---: | ---: | ---: |
| Unread clone | 3,003 / 288,120 | 3,003 / 288,120 | 3,003 / 202,777 |
| Decoded clone | 4,003 / 312,120 | 4,003 / 314,520 | 3,003 / 202,777 |
| Decoded clone, append and serialize | 6,017 / 630,281 | 5,417 / 603,881 | 4,004 / 366,531 |

## Controls

These are Callgrind instructions per operation on one host. Changes
compare the trial with unchanged pbrs. Clones exclude preparing the
source. Parse rows include parsing, full reads and dropping the results.

| Operation on shared input unless marked | pbrs | Trial | Change | Prost 0.14.6 |
| --- | ---: | ---: | ---: | ---: |
| Unread clone | 1,271,699 | 1,272,699 | +0.08% | 1,264,636 |
| Decoded clone | 1,609,708 | 1,628,019 | +1.14% | 1,264,636 |
| Decoded clone, append and serialize | 3,325,760 | 3,130,231 | −5.88% | 3,108,183 |
| Same operation on a slice | 3,319,688 | 3,120,744 | −5.99% | 3,107,846 |
| Parse, read, clone, drop source, read copy | 6,233,656 | 6,251,656 | +0.29% | 5,343,186 |
| Parse and read | 4,077,799 | 4,077,799 | 0.00% | 3,784,657 |
| Decoded clone of seven uint64 values | 484 | 520 | +7.57% | 220 |

The extra space helped callers that appended immediately. A caller
cloning seven uint64 values without editing requested 168 bytes instead
of 160. Even a full 16-value vector with no spare slot took 3.52% more
instructions. A future experiment should use the caller's knowledge that
it will append and leave ordinary clones alone.

Both builds passed the [public checks](../sx-packed-copy/values.rs),
including independent edits, canonical input pointer reuse, owner release,
overlong and narrowed inputs, fixed-width merges and a `Send` element
that lacks `Sync`. The instruction regressions ruled out promotion.
Elapsed time, full conformance and multi-host performance remain untested
for this trial.

## Reproduce

Read all 53 cases, including one, six, seven and sixteen uint64 values.
The fresh [baseline](sx-base.jsonl) and [Prost](sx-prost.jsonl) captures
matched every prior row. The [trial](sx-trial.jsonl) uses the same
[format and fixtures](../sx-packed-copy/README.md#replay).
[Baseline hashes](base.sha256) and [trial hashes](trial.sha256)
identify the builds.

```bash
d=docs/evidence/sx-packed-edit
prev=docs/evidence/sx-packed-copy
python3 -B "$prev/sx_cost.py" "$d"
cmp "$prev/sx-base.jsonl" "$d/sx-base.jsonl"
cmp "$prev/sx-prost.jsonl" "$d/sx-prost.jsonl"
```

Set `SX_GRPC_DIR` using the [SX instructions](../../../bench/sx/README.md)
and cache locked dependencies. The run used Linux x86-64, CPU 4, Rust
1.100.0, protoc 35.1, Valgrind 3.24 and the owned-message profile with
release optimization level 3, fat LTO, one codegen unit and unoptimized
build scripts. Choose an available CPU. The commands change only the
temporary copy.

```bash
set -euo pipefail
d=docs/evidence/sx-packed-edit
prev=docs/evidence/sx-packed-copy
out=$(mktemp -d)
cpu=4
for arm in base trial; do
    taskset -c "$cpu" bash "$d/sx.sh" "$out" "$arm"
done
for role in trial base prost; do
    taskset -c "$cpu" python3 -B "$prev/sx_cost.py" "$out" "$role"
done
python3 -B "$prev/sx_cost.py" "$out"
python3 -B "$d/growth.py" "$out"
(cd "$out" && sha256sum -c trial.sha256)
taskset -c "$cpu" bash "$prev/values.sh" "$out"
patch --fuzz=0 --batch -R -d "$out/src" -p1 -i "$PWD/$d/clone.patch"
(cd "$out" && sha256sum -c base.sha256)
taskset -c "$cpu" bash "$prev/values.sh" "$out"
```
