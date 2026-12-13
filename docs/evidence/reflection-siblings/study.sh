#!/usr/bin/env bash
# Keep PK-18h's timing and comparison rules. Rename the candidate and
# control, highlight fresh operations and inspect serialize's stack frame.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../reflection-preflight"
if [[ ${1:-} == --prepare ]]; then
    test -e probe/src/main.rs
else
    scratch=$(mktemp -d)
    trap 'rm -f "$scratch"/{timing,report,frames}.py; rmdir "$scratch"' EXIT
    cd "$scratch"
fi
for file in timing.py report.py frames.py; do
    sed -e 's/"nested"/"growth"/g; s/"access"/"direct"/g' \
        -e 's/Serialize>::encode::<alloc::vec::Vec<u8>>/Serialize>::serialize/g' \
        -e 's/"encode"/"serialize"/g' \
        -e 's|nested/reuse|payload-16384/fresh|g; s|child-words/reuse|child-words/fresh|g' \
        -e 's|control-2-2/reuse|depth-4/reuse|g' \
        -e 's|depth-64/reuse|depth-64/fresh|g; s|payload-16384/reuse|empty/length|g' \
        -e 's|expanded/length|several-15/fresh|g; s|words-7/reuse|several-16/fresh|g' \
        "$prior/$file" > "$file"
done
if [[ ${1:-} != --prepare ]]; then
    python3 -B report.py "$study" "$@"
fi
