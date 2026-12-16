#!/usr/bin/env bash
set -euo pipefail
d=${1:?path to first/clone}
sed 's/^PROFILE =.*/PROFILE = ["split1024", "unique1024", "same1024", "unique256", "pairs1024", "labels16"]/' "$d/profile.py" > "$d/distinct.py"
for arm in base fast; do
    python3 -B "$d/distinct.py" "$d/extras" "$arm" > "$d/extras/$arm.jsonl"
    objdump -Cd "$d/bytes/$arm/time" |
        sed -n '/<pbrs::runtime::layout::clone_byte_items>:$/,+7p; /<pbrs::runtime::layout::clone_byte_run>:$/,+7p; /<pbrs::runtime::layout::clone_byte_neighbors::.*>:$/,+9p' > "$d/$arm.stack"
    test -s "$d/$arm.stack"
done
