#!/usr/bin/env bash
set -euo pipefail
d=${1:?path to first/parse or first/clone}
sed 's/^PROFILE =.*/PROFILE = ["split1024", "unique1024", "same1024", "draw4", "draw16", "draw32", "pairs1024", "labels16"]/' "$d/profile.py" > "$d/dictionary.py"
for arm in base fast; do
    python3 -B "$d/dictionary.py" "$d/extras" "$arm" > "$d/extras/$arm.jsonl"
    objdump -Cd "$d/bytes/$arm/time" |
        sed -nE '/<pbrs::runtime::(layout::(reuse_after_miss|reuse_cloned_bytes|clone_byte_items|clone_byte_run|clone_byte_neighbors)|decode::(dense_matches|reuse_byte_slots)).*>:$/,+11p' |
        sed 's/[[:space:]]*$//' > "$d/$arm.stack"
    test -s "$d/$arm.stack"
done
