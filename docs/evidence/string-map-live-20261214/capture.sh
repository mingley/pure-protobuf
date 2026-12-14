#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
label=$1
for link in old new; do
    cpu=$2
    if [[ $link == new ]]; then cpu=$3; fi
    (
        cd "$label/$link"
        python3 -B "$study/live.py" --profile
        python3 -B "$study/live.py" --cpu "$cpu"
        python3 -B "$study/live.py" --retained-cpu "$cpu"
    )
done
(
    cd "$label/old"
    sed -e 's/^for case in .*/for case in sharereuse2 sharevalueedgereuse2; do/' \
        -e 's/pbrs rpc/pbrs 512/' \
        "$study/../string-map-output-20261214/stacks.sh" > stacks.sh
    bash -c 'source stacks.sh' "$study/../string-map-output-20261214/stacks.sh"
)
