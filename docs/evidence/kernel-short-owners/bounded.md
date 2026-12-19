# Bounding the cost of gathering a mixed array

The [first experiment](README.md) copied every surviving payload, even
when only one long value had changed. This [incremental patch](bounded.patch)
keeps the immutable run in those cases. Apply it after [mixed.patch](mixed.patch)
only in a second exported tree. The measured harness stays on `f263f997`.

[Every case](bounded/tables.md) · [CPU samples](bounded/timing.csv.gz)
· [Heap](bounded/heap.csv.gz) · [Checks](bounded/checks.txt)
· [Versions](bounded/versions.txt) · [Allocator verification](validation.md)
· [Counting headers](prefilter.md)

## Results

Peak requested and usable bytes stayed at or below baseline on all
51 inputs with each allocator. Only ten half-edited inputs changed
request counts. The 1,024-value distinct case still took four requests
for its first clone and zero for its second. The long-value peaks
returned to 19,472 bytes for one edit and 35,744 for half the slots.

The count still reads each original range before rejecting a sparse
clone. **One edit among 1,024 distinct values took about three times
the baseline CPU time.** This version remains disabled.

| First clone · 1,024 distinct | Base ns | Repeat ns | Bounded ns | C ns | Base / bounded | C / bounded | Wins vs C |
|---|---:|---:|---:|---:|---:|---:|---:|
| glibc · one edit | 1,424.7 | 1,376.7 | 4,154.9 | 7,276.1 | 0.338× | 1.755× | 8/8 |
| glibc · half edited | 29,151.3 | 29,138.7 | 6,446.3 | 7,270.2 | 4.477× | 1.135× | 7/8 |
| jemalloc · one edit | 1,311.6 | 1,305.9 | 4,113.2 | 7,330.9 | 0.320× | 1.787× | 8/8 |
| jemalloc · half edited | 19,948.7 | 19,973.5 | 6,824.7 | 7,347.7 | 2.946× | 1.069× | 8/8 |

First clones beat C in every block for 23/30 cases on glibc and 25/30
on jemalloc. The eight-value half-edited clone still lost all blocks on
both allocators. So did every parse-and-edit operation. The empty-value
half-edited reclone slowed to 0.600× and 0.605× baseline respectively.
Both native and strict-provenance Miri tests passed, three each. All 51
wire comparisons matched both Rust executables and C.

## Decision rule

The checked sizing pass counts live nonempty header owners and untouched
indices while resolving payloads. Edited payload bytes cancel because
both strategies own them. On x86-64, for *n* slots, *i* indices covering
*b* bytes and *h* nonempty edited headers, gathering requires both

- `8 × i < 24 × h`, so the ranges for untouched slots alone cost less
  than the displaced vector headers
- `8 × n + b + 72 < 16 × n + 24 × h`, so all ranges, surviving bytes,
  the variable run and two reference counts fit within the cost of the
  old slot vector and the displaced headers.

The implementation derives the sizes from Rust types. Both tests are
conservative about savings from the destination arena's bookkeeping.
The estimate counts requested bytes. Allocator rounding and the source
message's lifetime can still affect the observed peak. All-header arrays
keep the existing packing behavior. Untouched arrays still share a run.

## Reproduce

Replay these results from the repository root with
`python3 -B docs/evidence/kernel-short-owners/report.py docs/evidence/kernel-short-owners/bounded`.
The report column named Compact represents this bounded arm.

Start with the [first build](README.md#reproduce), which left its patch
applied to `$out/source`. Use the same CPU, compiler, libraries and locked
inputs. Keep the outputs separate.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
second=$(mktemp -d)/bounded
mkdir "$second"
cp -R "$out"/{source,generated,table,base,base-heap,upb,upb-heap} "$second/"
patch --batch --fuzz=0 -d "$second/source" -p1 < "$d/bounded.patch"
export BATCH_RS="$second/generated/generated.rs"
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$second/target-compact"
for suffix in '' '-heap'; do
    cargo build --release --locked --manifest-path "$second/source/bench/kernel/Cargo.toml" \
        --bin kernel-bench ${suffix:+--features=count}
    cp "$CARGO_TARGET_DIR/release/kernel-bench" "$second/compact$suffix"
done
{
    sha256sum "$d/bounded.patch"
    cd "$second"
    sha256sum table generated/batch.u.pb.rs {upb,base,compact}{,-heap}
} > "$second/versions.txt"
bash "$d/verify.sh" "$second"
bash "$d/verify.sh" "$second" miri
python3 -B "$d/screen.py" "$second" --check
taskset -c "$cpu" python3 -B "$d/screen.py" "$second" --heap
taskset -c "$cpu" python3 -B "$d/screen.py" "$second" --timing
python3 -B "$d/report.py" "$second"
```

Use the within-block ratios for each experiment. The two experimental
binaries run in separate comparisons against the same baseline.
