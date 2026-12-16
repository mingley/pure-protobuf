#!/usr/bin/env bash
# Apply after stages.sh restored the source baseline.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?scratch directory}
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
bash docs/evidence/sx-record-edit/prepare.sh "$out/widths"
sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$out/widths/build.sh"
for arm in base trial; do
    if [[ $arm == trial ]]; then
        patch --fuzz=0 --batch -d "$out/src" -p1 -i "$d/edit.patch"
    fi
    bash "$out/widths/build.sh" "$out/widths/$arm"
    (cd "$out" && sha256sum src/src/packed.rs "widths/$arm/time" "widths/$arm/count" target/record-probe/src/main.rs src/bench/sx/Cargo.lock > "widths/$arm.sha256")
    python3 -B "$out/widths/measure.py" profile "$out/widths/$arm" pbrs
done
python3 -B "$out/widths/measure.py" profile "$out/widths/base" prost
for arm in base trial; do
    cp "$out/widths/$arm/pbrs.json" "$out/widths/$arm.json"
done
cp "$out/widths/base/prost.json" "$out/widths/prost.json"
python3 -B "$d/widths.py" "$out/widths"
