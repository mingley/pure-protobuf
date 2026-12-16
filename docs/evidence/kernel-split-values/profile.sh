#!/usr/bin/env bash
# Run after replay.sh /absolute/first/parse parse, before elapsed-time runs.
set -euo pipefail
d=${1:?expected parse build directory}
sed 's/^PROFILE =.*/PROFILE = ["split1024", "unique1024", "labels16"]/' "$d/profile.py" > "$d/split.py"
for arm in base fast; do
    python3 -B "$d/split.py" "$d/extras" "$arm" > "$d/extras/$arm.jsonl"
    objdump -Cd "$d/bytes/$arm/time" |
        sed -n '/<pbrs::runtime::decode::append_nonempty>:$/,+7p' > "$d/$arm.stack"
    test -s "$d/$arm.stack"
done
