#!/usr/bin/env bash
# With no arguments, check the saved results without building or timing anything.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    exec python3 -B "$here/compare.py"
elif [[ $# != 1 ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
: "${REPEAT_CPU:?choose an allowed CPU below the highest one}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit(f"REPEAT_CPU must be an available CPU other than {max(allowed)}")
PY
mkdir -- "$1"
cd -- "$1"
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for revision in base trial; do
    bash "$here/prepare.sh" "$revision"
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --locked --release --bin ownership \
            --manifest-path src/tests/proof/codec_benchmark/Cargo.toml "${flags[@]}"
        cp target/release/ownership "$revision.$mode"
    done
    bash "$here/profile.sh" "$revision"
done
python3 -B "$here/compare.py" --capture "$REPEAT_CPU"
