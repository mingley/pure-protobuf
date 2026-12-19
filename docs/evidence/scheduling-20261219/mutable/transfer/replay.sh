#!/usr/bin/env bash
set -euo pipefail
out=${1:?Supply a new absolute path}
cpu=${2:-3}
[[ $out == /* && ! -e $out ]]
mkdir "$out"
data=$(cd "$(dirname "$0")" && pwd)
git clone --quiet --local --no-checkout . "$out/source"
cd "$out/source"
git checkout --quiet --detach 46b439dd8e0ed517ad5eff0fcb55bb046371b013
cp -r bench/kernel "$out/harness"
sed -i 's@path = "../.."@path = "../source"@' "$out/harness/Cargo.toml"
cp "$data/driver.rs" "$out/harness/"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
if [[ -n ${BENCH_LOCK:-} ]]; then
    exec 9>"$BENCH_LOCK"
    flock -s 9
fi
for arm in base current; do
    if [[ $arm == current ]]; then git apply "$data/../empty-header.patch" "$data/../move.patch"; fi
    export CARGO_TARGET_DIR="$out/build-$arm"
    for suffix in '' '-alloc'; do
        options=()
        if [[ -n $suffix ]]; then options+=(--features count); fi
        cargo build --locked --release --manifest-path "$out/harness/Cargo.toml" --bin kernel-bench "${options[@]}"
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$arm$suffix"
    done
done
if [[ -n ${BENCH_LOCK:-} ]]; then flock -u 9; flock 9; fi
taskset -c "$cpu" python3 -B "$data/compare.py" "$out" --capture
