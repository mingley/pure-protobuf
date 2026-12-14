#!/usr/bin/env bash
# Keep the original 52-fixture consumer and both baseline executables.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} == --prepare ]]; then
    bash "$study/../reflection-fixed-length/study.sh" --prepare
    cp "$study/frames.py" frames.py
    # Keep all six measurements after each swap, including first-fixture controls.
    sed -i -e 's/^targets = .*/targets = ("double-9", "words-9", "one", "double", "words", "several-9")/' \
        -e 's/first-double"/first-double-9"/; s/first-words"/first-words-9"/' \
        -e 's/for case in cases:/for case in targets:/' orders.py
else
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp"/{timing,report}.py; rmdir "$tmp"' EXIT
    cd "$tmp"
fi
for file in timing.py report.py; do
    sed -e 's/"nested"/"checked"/g; s/"access"/"shape"/g' \
        -e 's|expanded/length|double-9/length|g; s|words-7/reuse|words-9/length|g' \
        -e 's|"control-2-2/reuse"|"one/reuse", "several-9/length", "double/length", "words/length"|' \
        "$study/../reflection-preflight/$file" > "$file"
done
if [[ ${1:-} != --prepare ]]; then
    python3 -B report.py "$study" "$@"
fi
