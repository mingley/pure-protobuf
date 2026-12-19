# Bounding the cost of gathering a mixed array

The [first experiment](README.md) copied every surviving payload, even
when only one long value had changed. This [incremental patch](bounded.patch)
keeps the immutable run in those cases. Apply it after [mixed.patch](mixed.patch)
only in a second exported tree. The measured harness stays on `f263f997`.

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
