#!/usr/bin/env bash
# Reuse the pinned PK-18af consumer, lockfile, feature isolation and capture.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=15551cf3394db48dffe026c3edd0dd792196fb39
after=a999961defecb36ae6d34fa96118b65e28a7fca1
entry=docs/evidence/reflection-json-entry
export controls="$here/../reflection-json-seen/controls.txt"
# Keep the same 46 inputs and change only the source pins and final report.
script=$(git -C "$repo" show "$before:$entry/build.sh" |
    sed -e "s/^before=.*/before=$before/;s/^after=.*/after=$after/" \
        -e '/^for side in before after peer;/i cat "$controls" >> cases.txt' \
        -e '/^python3 -B "\$here\/results.py"/d')
bash -c "$script" "$repo/$entry/build.sh" "${1:?pass a new scratch directory}"
python3 -B "$here/results.py" --folder "$1" "${@:2}"
