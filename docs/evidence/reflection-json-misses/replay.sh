#!/usr/bin/env bash
# Run from the repository root. Reuse the pinned, locked PK-16c consumer.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git rev-parse --show-toplevel)
base=574b01d915c824591d25639a51a794d9dba575d5
export trial_dir="$here"
export digest=5841fc98ab4b2209751af8a2df2539fff8fb592b61e28c98c1d2f427f8452642
export more="$repo/docs/evidence/reflection-json-keys"
export CPU=${CPU:-0}
[[ $CPU =~ ^[0-9]+$ && $# -ge 1 && $# -le 2 && (${2:-} == --check || $# == 1) ]] || {
    echo "Usage: bash $0 NEW_DIRECTORY [--check]" >&2
    exit 2
}
entry=docs/evidence/reflection-json-entry/build.sh
script=$(git show "$base:$entry" |
    sed -e "s/^before=.*/before=$base/;s/^after=.*/after=$base/" \
        -e '/^for side in before after peer;/i cat "$more/../reflection-json-seen/controls.txt" "$more/../reflection-json-ignored/controls.txt" >> cases.txt\npython3 -B "$more/cases.py" >> cases.txt' \
        -e '/^        echo "$source" > "$side\/source"/a\        if [[ $side == after ]]; then\n            (cd probe/pbrs-0.2.4 && patch --batch -p1 < "$trial_dir/candidate.patch")\n            echo "$digest  probe/pbrs-0.2.4/src/json.rs" | sha256sum -c -\n            echo "$digest" > "$side/source"\n        fi' \
        -e '/^python3 -B "$prior\/capture.py"/,$d')
bash -c "$script" "$repo/$entry" "$1"

# Test serde_json preserve_order separately and compare all checked outputs.
order=docs/evidence/reflection-json-root/ordered.sh
script=$(git show "$base:$order" |
    sed -e "s/^source_pin=.*/source_pin=$base/" \
        -e '/^test .*cat after\/source/c test "$(cat after/source)" = "$digest"' \
        -e '/^git -C .*show .*:src\/json.rs/c echo "$digest  probe/pbrs-0.2.4/src/json.rs" | sha256sum -c -')
bash -c "$script" "$repo/$order" "$1"
if [[ ${2:-} == --check ]]; then exit; fi
cd "$1"
capture=docs/evidence/reflection-json-names/capture.py
sed -i "s/(\"4\", \"3\")/(\"$CPU\",)/;s/cpu == \"4\"/cpu == \"$CPU\"/" "$capture"
python3 -B "$capture"
python3 -B "$more/recheck.py"
python3 -B "$here/controls.py" "$PWD" "$CPU"
python3 -B "$here/check.py" "$PWD"
