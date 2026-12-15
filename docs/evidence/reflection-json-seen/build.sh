#!/usr/bin/env bash
# Reuse the pinned PK-18ae consumer, lockfile, feature isolation and capture.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=d7ab46afafe8914af38e2fdad2072658fa15873e
after=e6a00458238cdb8c6df638000d3e35e50da0bd2a
if [[ ${2:-} == --trial ]]; then after=5f12389edce48d9aaa6963eb56fd8bc1d0e31675; fi
entry=docs/evidence/reflection-json-entry
export controls="$here/controls.txt"
# Only the source pins, six additional inputs and the final report change.
script=$(git -C "$repo" show "$before:$entry/build.sh" |
    sed -e "s/^before=.*/before=$before/;s/^after=.*/after=$after/" \
        -e '/^for side in before after peer;/i cat "$controls" >> cases.txt' \
        -e '/^python3 -B "\$here\/results.py"/d')
bash -c "$script" "$repo/$entry/build.sh" "${1:?pass a new scratch directory}"
python3 -B "$here/results.py" --folder "$1" "${@:2}"
