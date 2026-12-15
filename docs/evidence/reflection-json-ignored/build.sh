#!/usr/bin/env bash
# Reuse the pinned PK-16a consumer, lockfile, feature isolation and capture.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=901a86211b382166135144f14c98df543fc90b1a
after=55d06dcd4962f97236fef822f5d53ac0457a00cc
if [[ ${2:-} == --trial ]]; then after=e6aff8836218cd2b8666b7bb02f43bc06b121b43; fi
entry=docs/evidence/reflection-json-entry
export controls="$here/../reflection-json-seen/controls.txt"
export extra_cases="$here/controls.txt"
if [[ ${2:-} == --ordered ]]; then
    order=docs/evidence/reflection-json-root/ordered.sh
    script=$(git -C "$repo" show "$before:$order" | sed "s/^source_pin=.*/source_pin=$after/")
    exec bash -c "$script" "$repo/$order" "${1:?pass the completed study directory}"
fi
# Add sixteen controls to the 46 original cases.
script=$(git -C "$repo" show "$before:$entry/build.sh" |
    sed -e "s/^before=.*/before=$before/;s/^after=.*/after=$after/" \
        -e '/^for side in before after peer;/i cat "$controls" "$extra_cases" >> cases.txt' \
        -e '/^python3 -B "\$here\/results.py"/d')
bash -c "$script" "$repo/$entry/build.sh" "${1:?pass a new scratch directory}"
python3 -B "$here/results.py" --folder "$1" "${@:2}"
