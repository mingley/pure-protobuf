#!/usr/bin/env bash
# Build and profile only. Start paired timings separately after inspecting all controls.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git rev-parse --show-toplevel)
cd "$root"
out=${1:?pass an empty absolute scratch directory}
[[ $out == /* && ! -e $out/src ]]
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
copy="$root/docs/evidence/sx-packed-copy"
prev="$root/docs/evidence/sx-packed-mutation"
for arm in base trial; do
    bash "$here/sx.sh" "$out" "$arm"
    python3 -B "$here/traffic.py" > "$out/traffic-$arm.jsonl"
done
python3 -B "$here/check_traffic.py" "$out"
bash "$copy/values.sh" "$out"
unlink "$out/target/large-probe/src/bin/values.rs"
# Reuse the same generated consumers as PK-14x with this trial in place.
cp "$prev/stages.sh" "$prev/widths.sh" "$out"
ln -s "$prev/stages.patch" "$out/"
ln -s "$prev/widths.py" "$out/"
ln -s "$here/edit.patch" "$out/"
bash "$out/stages.sh" "$out"
bash "$copy/values.sh" "$out"
bash "$prev/profile.sh" "$out"
for role in base trial prost; do
    python3 -B "$copy/sx_cost.py" "$out" "$role"
done
python3 -B "$copy/sx_cost.py" "$out"
bash "$out/widths.sh" "$out"
