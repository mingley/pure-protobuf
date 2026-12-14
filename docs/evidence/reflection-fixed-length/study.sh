#!/usr/bin/env bash
# Keep the same fixtures, sampling order and CSV columns as PK-18m.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} == --prepare ]]; then
    bash "$study/../reflection-packed-preflight/study.sh" --prepare
    sed -i -e 's/("sint", "words")/("double", "words", "one")/' \
        -e 's/first-sint/first-double/; s/targets\[1:\]/targets[1:2]/' \
        -e '/"first-words"/a\    ("first-one", ("empty", targets[2]), targets[2:]),' \
        -e '/^    selected = /c\    selected = {}\n    for case in cases:\n        op = "/reuse" if case == "one" else "/length"\n        selected[case + op] = (swap[0] if case in swap else case) + op' orders.py
    # Preserve the six independently specialized length helpers in the frame report.
    sed -i -e 's/if "DynamicMessage" not in line:/if "DynamicMessage" not in line and "pbrs::dynamic::grouped_fixed_len" not in line:/' \
        -e '/name = "compute_size"$/a\        elif "pbrs::dynamic::grouped_fixed_len" in line:\n            name = "fixed_" + line.split("closure#")[1].split("}")[0]' frames.py
else
    scratch=$(mktemp -d)
    trap 'rm -f "$scratch"/{timing,report}.py; rmdir "$scratch"' EXIT
    cd "$scratch"
    for file in timing.py report.py; do
        sed -e 's/"nested"/"checked"/g; s/"access"/"shape"/g' \
            -e 's|expanded/length|sint/reuse|g; s|words-7/reuse|words/reuse|g' \
            "$study/../reflection-preflight/$file" > "$file"
    done
fi
sed -i -e 's|sint/reuse|double/length|g; s|"words/reuse"|"words/length"|g; s|control-2-2/reuse|one/reuse|g' report.py
if [[ ${1:-} != --prepare ]]; then
    python3 -B report.py "$study" "$@"
fi
