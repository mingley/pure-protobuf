#!/usr/bin/env bash
# Reuse the original consumer, batch counts, fixtures and paired timing driver.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../reflection-siblings"
prev="$study/../reflection-preflight"
if [[ ${1:-} == --prepare ]]; then
    test -f probe/src/main.rs
    sed -e 's/"several-15", "several-16"/"sint", "words"/' \
        -e 's/first-15/first-sint/; s/first-16/first-words/' \
        -e 's|/fresh|/reuse|g; s/ and alloc > 0//' "$prior/orders.py" > orders.py
    sed -e '/^    for ext in /i\    if label == "peer":\n        continue' \
        -e 's@name + "/fresh": stats\[key + "/fresh"\]@name + op: stats[key + op]@' \
        -e 's|zip(cases, keys, strict=True)}|zip(cases, keys, strict=True) for op in ("/fresh", "/reuse", "/length")}|' \
        "$prior/spread.py" > spread.py
    # The optimized dispatcher may be inlined. Keep the frame for each remaining helper.
    sed -e 's/"nested"/"checked"/g; s/"access"/"shape"/g' \
        -e '/name = "encode"$/a\        elif line.endswith(">::encode_one::<alloc::vec::Vec<u8>>"):\n            name = "encode_one"\n        elif line.endswith(">::encode_fields::<alloc::vec::Vec<u8>>"):\n            name = "encode_fields"' \
        -e 's/assert set(result) == {"text", "encode", "compute_size"}/assert "compute_size" in result and ("encode" in result or {"encode_one", "encode_fields"} <= result.keys())/' \
        "$prev/frames.py" > frames.py
else
    scratch=$(mktemp -d)
    trap 'rm -f "$scratch"/{timing,report}.py; rmdir "$scratch"' EXIT
    cd "$scratch"
fi
for file in timing.py report.py; do
    sed -e 's/"nested"/"checked"/g; s/"access"/"shape"/g' \
        -e 's|expanded/length|sint/reuse|g; s|words-7/reuse|words/reuse|g' \
        "$prev/$file" > "$file"
done
if [[ ${1:-} != --prepare ]]; then
    python3 -B report.py "$study" "$@"
fi
