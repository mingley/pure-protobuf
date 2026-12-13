#!/usr/bin/env bash
# Run inside the study directory after building both consumers.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213/profile.sh"
rev=${1:?use base or trial}
profile() (
    suite=$1
    case=$2
    n=$3
    mkdir -p "profiles/$case"
    cp "$suite/$rev.time" "profiles/$case/"
    cd "profiles/$case"
    sed -e "s/readrange 256/$case $n/" \
        -e "s/read 256 int64 IDs, one to ten bytes each/$case $n/" "$prior" > profile.sh
    bash -c 'source profile.sh' "$prior" "$rev"
)
profile segments parseeight 16
profile empty parseexpanded 256
profile empty parseempty 2
