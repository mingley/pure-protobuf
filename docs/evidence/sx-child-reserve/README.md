# Should we reserve more space for short child lists?

**December 15, 2026 · PK-33n · local dev-loop · [Replay](#replay) · [Standard SX results](../sx-count-read/README.md#standard-sx-results)**

**Keep the current parser.** Looking ahead saved a request and 560 bytes
of allocator traffic on the eight-child SX `Nested`. On ten children,
slice parse and drop took **2.83% longer** at p50 in both the initial
run and a recheck. A malformed eighth child also cost 560 extra bytes.
The experiment stayed in a scratch build.

## What changed

The [existing parser](../sx-child-storage/README.md#why-eight-children-need-a-second-allocation)
reserves seven slots, then grows to 14. The [trial](trial.py) checks
new lists with initial estimates of five to eight slots. If it finds
more complete frames than estimated, it doubles the initial reservation.
It checks up to nine frames in total, including the original four.
The extra scan stops at a different tag, a multi-byte length or an
incomplete frame. The merge loop still validates the contents.

This uses the shipping owned-message profile at
[`679f831`](https://github.com/mingley/pure-protobuf/commit/679f831bb1761be1769208ab9ce3053bc3cf3737)
and Prost 0.14.6. The [31 inputs](measure_runs.py) include one to 12
children, exact estimates of five to eight, a 256-child run, empty and
uneven children, a 128-byte child, and a 4 KiB sibling after or between
runs. `list8` duplicates `Nested` as a fixture check.

Across 124 operations the trial saved one request in 40, with unchanged
live storage on both slice and shared inputs in all 62 cases. Instructions
fell in 46 operations and rose by over 1% in ten. These are slice parse
and drop costs per call. Byte totals include reallocation.

| Case | Requests | Requested bytes | Instructions | Prost instructions |
|---|---:|---:|---:|---:|
| Nested | 15 → 14 | 2,104 → 1,544 | 9,715 → 9,424 | 10,701 |
| Nested without leaves | 5 → 4 | 1,864 → 1,304 | 5,094 → 4,935 | 7,824 |
| Seven, exact fit | 7 → 7 | 816 → 816 | 5,100 → 5,158 | 7,354 |
| Eight, exact fit | 7 → 7 | 896 → 896 | 5,415 → 5,489 | 7,954 |
| Ten | 17 → 16 | 2,392 → 1,752 | 10,727 → 11,284 | 12,937 |

[Instruction profiles](detail.jsonl) at eight and 128 calls found the
same extra 58 and 74 instructions on the two exact fits. Neither needed
to grow. On ten children the 128-call profile shows `grow_one` falling
from 527 instructions to zero per call. Initial reservation rose from
119 to 541. The `malloc` calls inside `Branch::merge_inner` rose from
701 to 1,393 instructions despite the same number of leaves. The
empty-but-present case varied from +3.02% at eight calls to −2.79%
at 128. The allocator's state matters.

[Full read flamegraphs for Nested before](nested-base.svg) and [after](nested-trial.svg) ·
[Large before](large-base.svg) and [after](large-trial.svg)

## Which timing results repeated?

The first three columns give median p50 in ns across six orders of
base, trial and Prost. The percentages are median paired changes against
the base from a separate 12-pair recheck. Each recheck included a
second copy of the same base executable to measure variation.

| Parse plus operation | Base | Trial | Prost | CPU | p50 | p99 | Lower p50 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Nested slice drop | 596 | 611 | 621 | −6.59% | −4.68% | −7.53% | 12/12 |
| Nested slice read | 641 | 651 | 641 | −6.74% | −2.98% | −11.11% | 11/12 |
| Nested shared drop | 891 | 902 | 641 | −0.47% | 0.00% | −5.37% | 5/12 |
| Nested shared read | 931.5 | 941.5 | 691 | −2.08% | −0.11% | −6.48% | 7/12 |
| Ten slice drop | 701 | 726 | 756 | +2.28% | +2.83% | 0.00% | 0/12 |
| Ten shared drop | 1,051 | 1,077 | 776 | +2.00% | +2.90% | +1.49% | 1/12 |

The direction changed for `Nested` slice p50. On ten children, the
second base had p50 changes of 0.00% and −0.05% for slice and shared
drop. Repeating [all ten controls over the instruction limit](controls/repeat.jsonl)
confirmed that the slowdown on ten children persisted.

## Behavior on errors and edits

[The consumer](check.rs) checked 26 generated inputs with both owners
against Prost. Append, merge, clear and refill took the same requests
and bytes. All 75 `repeated_storage` tests passed on the regenerated
trial, including field 48, large siblings, 4 + 8 and 5 + 16 splits.

[Current](base-check.txt) and [trial](trial-check.txt) both retained
the first seven children and reported identical errors and cursor
positions for all five invalid endings on both inputs. The final
19-byte frame in `inner-full` ends with a tag missing its value. The
trial reserved 14 slots before the eighth child failed. Requested bytes
rose from 960 to 1,520 on slices and from 984 to 1,544 on shared input. Counting
complete frames cannot prove that the resulting vector will grow.

## Next target on shared input

In the [base profiles](windows.jsonl), `Wire::window` under
`Branch::merge_inner` used 580 of 12,336 instructions on each full
`Nested` read and zero when leaves were absent. Under
`Record::merge_inner` it used 58,000 of 4,077,782 for `Large` and
zero without leaves. The generated `Leaf` reads scalars from the
input slice and never consults the temporary owner. PK-33o should test
skipping those windows only when the generator can prove the child has
no use for them. Preserve sharing wherever children can retain input.

## Replay

Run these from the repository root with Python 3.10+.

```sh
d=docs/evidence/sx-child-reserve
python3 -B "$d/measure_runs.py"
python3 -B "$d/controls.py"
python3 -B "$d/details.py"
```

[Base](base.jsonl), [trial](trial.jsonl) and [Prost](prost.jsonl)
each start with 62 live measurements and give totals over four counted
and eight profiled calls per operation. [Timing rows](times.jsonl)
follow [the same convention](../sx-child-storage/README.md#what-ran)
with 4,001 samples per process, or 1,001 for `Large` and 256 children.
[Rechecks](repeat.jsonl) use 10,001. The first 20 lines from `details.py`
give instructions per call in total, vector growth, reservation, child
merge, parent merge and child `malloc`. The last four give shared read
totals and window costs under `Branch`, `Record`, `Nested` and `Large`.

A clean build at another path reproduced all 558 profile rows for
memory, both edit and error transcripts, and the detailed profiles.
[Eight large-message instruction totals](rebuild.jsonl) differed by
less than 0.001%. The [original binary hashes](hashes.txt) identify
the timed build. The executables contain absolute paths.

### Collect fresh data

Follow [SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
through fixture verification. Our sandbox used [reconstructed inputs](../sx-codec/README.md#reproduce-and-interpret).
We used Linux on AMD EPYC 9V74, Rust 1.100.0, protoc 35.1, Python 3.12
and Valgrind 3.24. Run in Bash with an absolute `SX_GRPC_DIR`.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-child-reserve"
work=$(mktemp -d)/study
bash "$d/build.sh" "$work"
for role in base trial prost; do
    python3 -B "$d/measure_runs.py" profile "$work" --role "$role"
done
for trace in "$work/"*.cg; do python3 -B "$work/tools/flame.py" "$trace"; done
taskset -c 0 python3 -B "$d/measure_runs.py" pair "$work"
taskset -c 0 python3 -B "$d/measure_runs.py" repeat "$work"
taskset -c 0 python3 -B "$d/controls.py" run "$work"
python3 -B "$d/measure_runs.py" replay "$work"
python3 -B "$d/details.py" collect "$work"
```

For the wider tag and merge tests, first provision the pinned Google
source and compiler with `bash scripts/conformance.sh` if needed.
Regenerate only inside the scratch tree.

```sh
git archive 679f831bb1761be1769208ab9ce3053bc3cf3737 \
    scripts/regen-generated.sh tests/repeated_storage.rs rustfmt.toml \
    protobuf-tonic pbrs-grpc examples | tar -x -C "$work/src"
mkdir -p "$work/src/target" "$work/src/third_party"
ln -s "$PWD/target/conformance-build" "$work/src/target/conformance-build"
ln -s "$PWD/third_party/protobuf" "$work/src/third_party/protobuf"
(
    export CARGO_TARGET_DIR="$work/regen-target"
    cd "$work/src"
    bash scripts/regen-generated.sh
    cargo test --locked -p pbrs --test repeated_storage
)
```
