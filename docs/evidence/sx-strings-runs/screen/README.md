# Why preserve the allocation order?

The first parser [`a625a24`](https://github.com/mingley/pure-protobuf/commit/a625a246eec833c53bd315b98d91bb813f2c0e69)
sped up decoding SX `Strings`. It also reversed the first two allocations
when reserving space for a run. A Massif trace for a sparse clone showed
the 1,776-byte vector buffer preceding the 24-byte header. The old parser
allocated the header first. [`a41a88d`](../README.md) restores that order.

## How we selected the controls

Nine of 84 operations had higher median batch p99 in both the
[first](trial/times.jsonl) and [second](confirm/times.jsonl) comparison
against `3dfc7e0`. We [checked all nine](recheck.jsonl) again with 24
pairs of 2,001 batches and 24 pairs of 10,001 individual operations.
Two batch medians stayed higher. These were ASCII slice read and
multibyte slice clone on the 1,025-byte inputs. A [longer run](long.jsonl)
covered both operations on both inputs. The multibyte clone still had
a higher single-operation p50 in 17 of 24 pairs and tied in three.

The first comparisons used executable paths of different lengths.
To control for path and run order, [this comparison](equal.jsonl)
sets `argv[0]` to the same string and rotates through all 24 orders of
four processes. It repeats the base binary under a second label to
estimate noise. Each process times 40,001 individual operations or
4,001 batches of 12.

| Multibyte slice clone, single operation | CPU | p50 | p99 | Lower p50 pairs |
| --- | ---: | ---: | ---: | ---: |
| Base repeated | +1.45% | 0.00% | +0.65% | 7/24 |
| Buffer first (`trial`) | +1.81% | +1.25% | 0.00% | 0/24 |
| Header first (`ordered`) | +0.20% | +0.06% | −0.54% | 5/24 |

Each change is the median of the 24 ratios to the base in the same
round. Restoring the order reduced the p50 penalty. Some tails still
varied. ASCII slice read batch p99 rose 4.35% with the restored order
and fell 0.22% on single operations. These small changes on a shared
host do not establish a general tail improvement. The 37-value sparse
controls never enter the 64-value UTF-8 fast path.

## Replay

Run from the repository root. [Binary hashes](hashes.txt) identify
the builds. The two standard reports here are for the first parser.

```sh
screen=docs/evidence/sx-strings-runs/screen
for order in pbrs prost; do
    python3 -B bench/sx/report.py "$screen/$order-first.jsonl"
done
python3 -B "$screen/recheck.py"
python3 -B "$screen/recheck.py" --long
python3 -B "$screen/equal.py"
```

## Collect fresh controls

Continue in the same shell after [building the probes](../README.md#collect-fresh-measurements).
The recheck selects the intersection of batch losses in the fresh runs.
The long and fixed-name comparisons always run the four sparse controls.

```sh
probe="$work/screen"
mkdir -p "$probe"/{base,ordered,confirm,src}
cp "$work/prior/"{time,count} "$probe/"
cp "$work/prior/time" "$probe/base/"
cp "$work/trial/"{time,count} "$probe/ordered/"
git archive a625a246eec833c53bd315b98d91bb813f2c0e69 \
    Cargo.toml Cargo.lock README.md build.rs src bench/sx \
    tests/proof/codec_benchmark/src/main.rs | tar -x -C "$probe/src"
PBRS_SRC="$probe/src" bash "$work/tools/build.sh" "$probe/trial"
cp "$probe/trial/time" "$probe/confirm/"
python3 -B "$old/measure.py" --trial profile "$probe/trial"
for run in trial confirm; do
    taskset -c 0 python3 -B "$old/measure.py" --trial pair "$probe/$run"
    taskset -c 0 python3 -B "$old/measure.py" --trial --single pair "$probe/$run"
done
taskset -c 0 python3 -B "$d/screen/recheck.py" run "$probe"
taskset -c 0 python3 -B "$d/screen/recheck.py" --long run "$probe"
taskset -c 0 python3 -B "$d/screen/equal.py" run "$probe"
for role in base trial ordered; do
    valgrind --tool=massif --trace-malloc=yes --massif-out-file="$probe/$role.out" \
        "$probe/$role/time" "$SX_GRPC_DIR/codec/data" sparse-u slice-clone 1 1 pbrs
done
```

## What changed for writes?

In the two [final sessions](../README.md#did-the-tail-improve),
14 batch operations and two single-operation controls had a higher
median p99 in both. The [follow-up](final.jsonl) checked these and
the paired losses in CPU, p50 or p99, plus shared writes as a control.
It used all 24 process orders on 22 cases, each with 2,001 batches
or 10,001 single operations. On the two single-operation controls
the paired p99 changes were +0.37% and +0.78%. Batch p99 remained
noisy. On SX slice clone, for example, the new build won 12 of 24
and the paired change was +0.06%.

Writing a parsed **1,024-byte slice** had a reproducible batch p50
penalty on both ASCII and multibyte text. Parse is outside the timer.
The [write check](writes.jsonl) used 40,001 individual writes or
1,001 batches. Values below are median changes per pair for ASCII.
Negative values favor the new build.

| Writes per sample | Slice CPU | Slice p50 | Slice p99 | Shared p50 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | +1.32% | 0.00% | +0.18% | −6.25% |
| 12 | +4.55% | +6.44% | +3.94% | −6.44% |
| 128 | +2.60% | +6.27% | −4.00% | −6.49% |

For multibyte text, slice p50 also rose 6.44% at 12 writes and 6.27%
at 128. Its batch p99 rose 4.58% at 12 and fell 9.42% at 128.
The slice writer still executed 2,176 instructions per write and
requested zero allocations. The linked `Strings` encoder had 286 instructions in both builds.
The disassembly matched after removing addresses and relocation offsets.
Its start address changed from `0x262b0` to `0x26a80`.

### Hold the encoder fixed

The [single-binary control](writer.sh) uses the same runtime and
encoder for both parses. It takes the previous generated field-1 loop
from `FieldMask.paths`, substitutes `Strings.values` and selects the
loop or `merge_run` during setup. Both use the new runtime's storage
helpers. The probe checks exact wire bytes before timing and writes
the same message to a reused buffer. Each parser runs twice in all
24 process orders. [Binary hash](writer.sha256) · [Measurements](common.jsonl)

Across both input types and texts, the paired p50 difference was
0.00% for singles and batches of 12, and at most 0.05% for batches
of 128. The different builds show a loss we could not reproduce by
changing the parser alone. This does not establish its cause. Check
an independent release consumer and another CPU before changing
the encoder. Keep both storage modes and both batch sizes visible.

To replay or collect these additional controls, use the same shell
as above. Build the writer last in the scratch target directory.

```sh
for mode in --final --writes --common; do
    python3 -B "$d/screen/equal.py" "$mode"
done
taskset -c 0 python3 -B "$d/screen/equal.py" --final run "$probe"
taskset -c 0 python3 -B "$d/screen/equal.py" --writes run "$probe"
PBRS_SRC="$work/src-trial" bash "$d/screen/writer.sh" "$work/tools" "$probe/common"
taskset -c 0 python3 -B "$d/screen/equal.py" --common run "$probe"
```
