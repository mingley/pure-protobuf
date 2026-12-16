#!/usr/bin/env bash
# A fresh directory keeps the native and peer feature graphs separate.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=d42169f4647127eea87e0ec180610470aba4e222
after=6072cbd336046387f2b99624c5a7b685e3834e75
if [[ ${2:-} == --ordered ]]; then
    order=docs/evidence/reflection-json-root/ordered.sh
    script=$(git -C "$repo" show "$before:$order" | sed "s/^source_pin=.*/source_pin=$after/")
    exec bash -c "$script" "$repo/$order" "${1:?completed study path}"
fi

export more="$here" CPU=${CPU:-0}
[[ $CPU =~ ^[0-9]+$ ]] || exit 2
entry=docs/evidence/reflection-json-entry/build.sh
# Start from the original locked consumer, then add the two earlier sets
# of controls, our key cases and a single configurable CPU placement.
script=$(git -C "$repo" show "$before:$entry" |
    sed -e "s/^before=.*/before=$before/;s/^after=.*/after=$after/" \
        -e '/^for side in before after peer;/i cat "$more/../reflection-json-seen/controls.txt" "$more/../reflection-json-ignored/controls.txt" >> cases.txt\npython3 -B "$more/cases.py" >> cases.txt' \
        -e '/^python3 -B "$prior\/capture.py"/,$d')
bash -c "$script" "$repo/$entry" "${1:?new scratch directory}"
(
    cd "$1"
    capture=docs/evidence/reflection-json-names/capture.py
    sed -i "s/(\"4\", \"3\")/(\"$CPU\",)/;s/cpu == \"4\"/cpu == \"$CPU\"/" "$capture"
    python3 -B "$capture"
    python3 -B "$here/recheck.py"
)
python3 -B "$here/report.py" "$1"
