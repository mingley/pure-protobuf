#!/usr/bin/env bash
# Apply the same timing and stack checks as PK-18k to the two new trials.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../reflection-siblings"
if [[ ${1:-} == --prepare ]]; then
    test -f probe/src/main.rs
    cp "$prior/orders.py" .
    sed 's/"growth"/"pair"/g' "$prior/trailing.py" > trailing.py
else
    scratch=$(mktemp -d)
    trap 'rm -f "$scratch"/{timing,report,frames}.py; rmdir "$scratch"' EXIT
    cd "$scratch"
fi
for file in timing.py frames.py report.py; do
    sed -e 's/"nested"/"pair"/g; s/"access"/"direct"/g' \
        -e 's/Serialize>::encode::<alloc::vec::Vec<u8>>/Serialize>::serialize/g; s/"encode"/"serialize"/g' \
        -e 's|nested/reuse|payload-16384/fresh|g; s|child-words/reuse|child-words/fresh|g' \
        -e 's|control-2-2/reuse|depth-4/reuse|g; s|depth-64/reuse|depth-64/fresh|g' \
        -e 's|expanded/length|several-15/fresh|g; s|words-7/reuse|several-16/fresh|g' \
        "$prior/../reflection-preflight/$file" > "$file"
done
if [[ ${1:-} != --prepare ]]; then
    python3 -B report.py "$study" "$@"
fi
