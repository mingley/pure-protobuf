#!/usr/bin/env bash
# Without arguments check the committed captures. A fresh run needs two CPUs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
if [[ $# == 0 ]]; then
    exec python3 -B "$here/screen.py"
fi
if [[ $# != 1 ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
: "${REPEAT_CPU:?choose a second allowed CPU}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit(f"REPEAT_CPU must be an available CPU other than {max(allowed)}")
PY
mkdir -- "$1"
cd -- "$1"
prior="$here/../packed-prefix-20261213/build.sh"
profile="$here/../packed-nine-20261213/profile.sh"
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
sed 's/^base=.*/base=cc3858be71d8af98245026924eeee5b222252453/' "$prior" > inputs-current.sh
bash -c 'source inputs-current.sh' "$prior" base
sha256sum --check "$here/sources.sha256"
(cd controls && bash "$profile" base)
for variant in suffix direct; do
    dest=.
    if [[ $variant == direct ]]; then
        dest=direct
        mkdir -p direct/{switch,segments,controls}
    fi
    patch -d src --batch --fuzz=0 -p1 < "$here/$variant.patch"
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --bins --manifest-path src/tests/proof/codec_benchmark/Cargo.toml "${flags[@]}"
        for suite in controls segments switch; do
            if [[ $dest == direct ]]; then cp "$suite/base.$mode" "$dest/$suite/"; fi
            cp "target/release/$suite" "$dest/$suite/trial.$mode"
        done
    done
    (cd "$dest/controls" && bash "$profile" trial)
    (cd "$dest" && python3 -B "$here/screen.py" --capture "$REPEAT_CPU")
done
python3 -B "$here/exposure.py" > exposure.json
python3 -B "$here/screen.py" --results "$PWD"
