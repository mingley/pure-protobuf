#!/usr/bin/env bash
# Apply after the clone comparison, with the trial patch still in place.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?scratch directory}
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
patch --fuzz=0 --batch -d "$out/sxtools" -p1 -i "$d/stages.patch"
for arm in trial base; do
    if [[ $arm == base ]]; then
        patch --fuzz=0 --batch -R -d "$out/src" -p1 -i "$d/edit.patch"
    fi
    FLAGS=stock bash "$out/sxtools/build.sh" "$out/stage-$arm"
    (cd "$out" && sha256sum src/src/packed.rs "stage-$arm/time" "stage-$arm/count" target/large-probe/src/main.rs src/bench/sx/Cargo.lock > "stage-$arm.sha256")
done
