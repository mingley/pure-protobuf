#!/usr/bin/env bash
# Run from scratch after build.sh, with the same label.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$1
mapfile -t generated < <(find target/release/build -path '*/out/pbrs/codec_cases.rs')
test "${#generated[@]}" -ge 1
for file in "${generated[@]}"; do
    cmp "${generated[0]}" "$file"
done
{
    wc -c < "${generated[0]}"
    sha256sum < "${generated[0]}"
    for link in old new; do
        size -A "$out/$link/field.time" | awk '$1 == ".text" {print $2}'
    done
} > "$out/size.txt"
cat "$out/size.txt"
for link in old new; do
    (cd "$out/$link" && python3 -B "$here/maps.py" collect --profile)
done
