# What makes cloning SX Large more expensive after a read?

**December 16, 2026.** A clone after reading all 1,000 records requested
**1,000 more allocations and 24,000 more bytes** than a clone of an
unread pbrs message. Each record has a packed unsigned field. Reading
materializes its values, and the clone copies that vector. The original
and its copy must remain independently editable.

[Baseline eaf9495](https://github.com/mingley/pure-protobuf/tree/eaf949585894c93a9e59e15edda4955ecea49b23) · [Unread clone](base-large-shared-clone.svg) · [Decoded clone](base-large-shared-warm.svg) · [SX results](../../benchmarks/README.md#sx-workloads)

## Shared input, per operation

| Operation | pbrs instructions | Prost 0.14.6 instructions | pbrs requests | Prost requests |
| --- | ---: | ---: | ---: | ---: |
| Clone an unread message, drop the copy | 1,271,699 | 1,264,636 | 3,003 | 3,003 |
| Clone a decoded message, drop the copy | 1,609,708 | 1,264,636 | 4,003 | 3,003 |
| Parse, clone, drop original, read copy | 5,571,462 | 5,073,016 | 8,006 | 6,814 |
| Parse, read original | 4,077,799 | 3,784,657 | 5,003 | 3,811 |

The first two rows exclude parsing and preparing the source. Prost
decodes packed values during parsing. The last two rows include parsing,
reading every field and dropping the result. All rows use the same
[reconstructed inputs](../sx-codec/README.md#reproduce-and-interpret).

Within pbrs, the cost of the packed clone helper rose by 223,956
instructions on the decoded message. Its direct calls to `malloc`
accounted for 189,756 of the 338,009 extra instructions overall. This
is inclusive Callgrind work on one host. It does not predict elapsed
time or the effect of changing the allocator.

## Decision

**Held.** The [trial](clone.patch) initialized both empty caches in
the destination box, keeping the wire owner, decoded values and fresh
output cache. All 17 instruction and allocation results matched the
baseline exactly. This build gained nothing from changing initialization.
The next comparison should isolate the cost of copying the decoded
values, including edits after cloning, cold full reads and retention
after the original is dropped.

The [same generated driver](sxclone.py) checked original and cloned
values, encoded output and independent edits on slices and shared bytes.
The [baseline](sx-base.jsonl), [trial](sx-trial.jsonl) and
[Prost](sx-prost.jsonl) rows each record input, operation, allocation
requests and requested bytes over four operations, then total, packed
clone and allocator instructions over eight operations. Prost has no
pbrs clone helper. The [source and binary](base.sha256)
[hashes](trial.sha256) identify the builds.

## Replay

From the repository root, read the saved counters. The following command
prints counts per operation.

```sh
d=docs/evidence/sx-packed-clone
python3 -B "$d/sx_cost.py" "$d"
```

To regenerate, follow the [SX input instructions](../../../bench/sx/README.md)
and set `SX_GRPC_DIR`. The local run used Linux x86-64, Rust 1.100.0,
protoc 35.1, Valgrind 3.24, CPU 4 and cached locked dependencies. It
used the owned-message profile, release optimization level 3, fat LTO,
one codegen unit and unoptimized build scripts. Select an available CPU.

```bash
set -euo pipefail
d=docs/evidence/sx-packed-clone
out=$(mktemp -d)
cpu=4
taskset -c "$cpu" bash "$d/sx.sh" "$out" base
for role in base prost; do
    taskset -c "$cpu" python3 -B "$d/sx_cost.py" "$out" "$role"
done
taskset -c "$cpu" bash "$d/sx.sh" "$out" trial
taskset -c "$cpu" python3 -B "$d/sx_cost.py" "$out" trial
python3 -B "$d/sx_cost.py" "$out"
```

The saved profiles can also regenerate the two caller diagrams.

```bash
for op in clone warm; do
    label=unread
    if [[ $op = warm ]]; then label=decoded; fi
    f="$out/base-large-shared-$op"
    python3 -B "$out/sxtools/flame.py" "$f.cg"
    sed -i "s/SX slice parse and full read, 8 fresh messages/SX shared, $label Large clone, 8 prepared inputs/" "$f.svg"
done
```
