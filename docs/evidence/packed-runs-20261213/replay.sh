#!/usr/bin/env bash
# With no arguments, check and summarize every archived sample without building.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    python3 -B "$here/reads.py" "$here/current/paired.json.gz"
    python3 -B "$here/reads.py" "$here/current/repeat.json.gz" --repeat
    for trial in direct guarded; do
        for suite in groups controls segments; do
            echo "=== $trial $suite ==="
            folder="$here/$trial/$suite"
            python3 -B "$here/screen.py" "$folder/paired.csv.gz" --suite "$suite"
            python3 -B "$here/screen.py" "$folder/long.csv.gz" --suite "$suite" --repeat
        done
    done
    exit
fi

if [[ $# != 2 || ! $1 =~ ^(current|direct|guarded)$ ]]; then
    echo "usage: bash replay.sh [current|direct|guarded NEW_DIRECTORY]" >&2
    exit 2
fi
: "${REPEAT_CPU:?choose a second available CPU for the longer windows}"
if [[ $1 == current ]]; then
    bash "$here/build.sh" "$2"
    cd "$2/groups"
    bash "$here/../packed-ten-byte-20261212/profile.sh" base
    python3 -B "$here/reads.py" paired.json.gz --capture
    taskset -c "$REPEAT_CPU" python3 -B "$here/reads.py" repeat.json.gz --capture --repeat
    exit
fi

bash "$here/build.sh" "$2" "$1"
cd "$2"
(cd groups && bash "$here/../packed-ten-byte-20261212/profile.sh" base trial)
for suite in groups controls segments; do
    (
        cd "$suite"
        python3 -B "$here/screen.py" paired.csv --capture --suite "$suite"
        taskset -c "$REPEAT_CPU" python3 -B "$here/screen.py" long.csv --capture --repeat --suite "$suite"
    )
done
