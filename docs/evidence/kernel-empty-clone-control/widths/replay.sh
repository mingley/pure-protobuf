#!/usr/bin/env bash
# Saved measurements only. Run from the repository root.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
check_profile() {
    local ir
    ir=$(gzip -cd "$1" | awk '/^summary:/ {print $2}')
    awk -F'"instructions": ' -v ir="$ir" '/"case": "unique1024"/ {count++; if (8 * $2 != ir) exit 1} END {if(count != 1) exit 1}' "$2"
}
check_profile "$here/base.cg.gz" "$here/base.jsonl"
for mode in unique blocks group many; do
    d=$here/$mode
    check_profile "$d/unique1024.cg.gz" "$d/fast.jsonl"
    git show a332b64237f135a716f9e9af3102ce1a24ef0b25:src/runtime/layout.rs > "$out/layout.rs"
    patch --silent --batch --fuzz=0 "$out/layout.rs" < "$d/edit.patch"
    head -1 "$d/pins.sha256" | sed 's|arm/src/runtime/||' | (cd "$out" && sha256sum -c - --quiet)
    python3 -B docs/evidence/kernel-payload-lifetime/widths.py "$d/widths.jsonl" | diff -u "$d/widths.md" -
done
for mode in group many; do
    for allocator in glibc jemalloc; do
        d=$here/$mode/$allocator
        gzip -cd "$d/timing.jsonl.gz" > "$out/timing.jsonl"
        python3 -B "$here/width.py" "$out" | diff -u "$d/table.md" -
    done
done
echo "Verified the four patched sources, five unique1024 profiles, 80 width rows and 1,440 timing rows."
