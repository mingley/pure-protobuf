# Cloning short decoded fields in SX Large

**Held · PK-14v · December 16, 2026.** Keeping up to six decoded
values inside each clone saved 600 allocation requests on SX Large.
Appending a value to each copy and serializing it took **2.56% more
instructions**. Unread clones also grew by 8,000 bytes. The runtime
keeps its current layout.

[Baseline 2ead65b](https://github.com/mingley/pure-protobuf/tree/2ead65b40166bb6c28e888d631b06372768bced9) · [Previous profile](../sx-packed-clone/README.md) · [SX benchmarks](../../benchmarks/README.md#sx-workloads)

## What changed for a caller?

These are simulated instructions per operation on shared input. The
percentage compares the trial with unchanged pbrs. No elapsed time,
throughput or multi-host speedup was measured.

| SX Large operation | pbrs | Trial | Change | Prost 0.14.6 |
| --- | ---: | ---: | ---: | ---: |
| Clone an unread message | 1,271,699 | 1,275,866 | +0.33% | 1,264,636 |
| Clone after reading all fields | 1,609,708 | 1,441,875 | −10.43% | 1,264,636 |
| Clone after reading, read copy | 1,921,723 | 1,755,890 | −8.63% | 1,534,822 |
| Clone after reading, serialize copy | 2,628,598 | 2,455,670 | −6.58% | 2,557,169 |
| Clone after reading, append and serialize | 3,325,760 | 3,410,747 | +2.56% | 3,108,183 |
| Parse, clone, drop source, read copy | 5,571,462 | 5,604,989 | +0.60% | 5,073,016 |
| Parse, read, clone, drop source, read copy | 6,233,656 | 6,038,745 | −3.13% | 5,343,186 |
| Parse and read every field | 4,077,799 | 4,085,743 | +0.19% | 3,784,657 |

Rows starting with clone exclude preparing the source. Each row includes
dropping the result. The append adds 42 to the end of every record's
`counts` list. The same operation on slice input also regressed by 2.65%.

## Why the savings disappear

SX Large has 200 records each with four, five, six, seven or eight
packed `uint32` values. The [trial](clone.patch) stores the first three
groups in a six-element array in the field's box when cloning decoded
values. It still copies the values and retains the wire owner. Growing
the copy needs a vector again. Larger fields pay for the bigger box
and still allocate the vector.

| Shared input | pbrs requests / bytes | Trial requests / bytes | Prost requests / bytes |
| --- | ---: | ---: | ---: |
| Large, unread clone | 3,003 / 288,120 | 3,003 / 296,120 | 3,003 / 202,777 |
| Large, decoded clone | 4,003 / 312,120 | 3,403 / 308,120 | 3,003 / 202,777 |
| Large, decoded clone, append and serialize | 6,017 / 630,281 | 6,017 / 638,281 | 4,004 / 366,531 |
| One uint64, decoded clone | 2 / 112 | 1 / 128 | 1 / 8 |
| Seven uint64s, decoded clone | 2 / 160 | 2 / 184 | 1 / 56 |

These are allocator requests and requested bytes. With seven values,
the generated `Numbers` clone used 4.26% more instructions. The next
candidate should keep the size of an unread field fixed and account
for the first edit. A shared `Arc<Vec<T>>` would require `T: Sync`
for a field to remain `Send`. The [public caller](values.rs) includes
a custom element that can move between threads but lacks `Sync`.

## What passed

The [driver](probe.patch) checked independent edits, encoded bytes,
source drop and shared-buffer release after an edit. Its generated
`Numbers` controls use only `counts`, with one, six, seven or sixteen
values descending from `u64::MAX`. These inputs exercise the cutoff
separately from the [reconstructed SX fixtures](../sx-codec/README.md#reproduce-and-interpret).
The public caller also checked setter-built values, pointer reuse for
canonical input, narrowing to uint32, overlong int64, fixed-width merges
and clone isolation. Both pbrs builds passed. Full conformance, alloc-only
builds and elapsed comparisons remain untested for this held trial.

## Replay

Read the 53 saved rows per build and compare the original 17 controls
with the previous study. Both unchanged pbrs and Prost matched exactly.

```bash
d=docs/evidence/sx-packed-copy
python3 -B "$d/sx_cost.py" "$d"
for role in base prost; do
    cmp <(head -17 "$d/sx-$role.jsonl") "$d/../sx-packed-clone/sx-$role.jsonl"
done
```

The [baseline](sx-base.jsonl), [trial](sx-trial.jsonl) and
[Prost](sx-prost.jsonl) files record input, operation, requests and
bytes over four operations, then total instructions, packed clone
instructions and direct allocator instructions over eight operations.
The last two counts are inclusive. Prost has no pbrs clone helper.
The [baseline hashes](base.sha256) and [trial hashes](trial.sha256)
identify the source, driver, lockfile and binaries.

For a fresh run, follow the [SX input instructions](../../../bench/sx/README.md)
and set `SX_GRPC_DIR`. Cache locked dependencies first. This run used
Linux x86-64, CPU 4, Rust 1.100.0, protoc 35.1, Valgrind 3.24 and the
owned-message profile with release optimization level 3, fat LTO, one
codegen unit and unoptimized build scripts. Choose an available CPU.
All patches apply to the temporary copy.

```bash
set -euo pipefail
d=docs/evidence/sx-packed-copy
out=$(mktemp -d)
cpu=4
for arm in base trial; do
    taskset -c "$cpu" bash "$d/sx.sh" "$out" "$arm"
done
for role in base trial prost; do
    taskset -c "$cpu" python3 -B "$d/sx_cost.py" "$out" "$role"
done
python3 -B "$d/sx_cost.py" "$out"
(cd "$out" && sha256sum -c trial.sha256)
taskset -c "$cpu" bash "$d/values.sh" "$out"
patch --fuzz=0 --batch -R -d "$out/src" -p1 -i "$PWD/$d/clone.patch"
(cd "$out" && sha256sum -c base.sha256)
taskset -c "$cpu" bash "$d/values.sh" "$out"
```
