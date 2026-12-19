#!/usr/bin/env bash
# Use a separate, clean scratch checkout at 46b439dd and the pinned generated fixtures.
set -euo pipefail
data=$(cd "$(dirname "$0")" && pwd)
src=${1:?isolated worktree}
peers=${2:?kernel harness output}
out=${3:?new absolute output directory}
cpu=${4:-3}
[[ $out == /* && ! -e $out && $peers == /* ]]
mkdir "$out"
cd "$src"
test "$(git rev-parse HEAD)" = 46b439dd8e0ed517ad5eff0fcb55bb046371b013
git diff --quiet HEAD --
export BATCH_RS="$peers/adjusted-current/generated.rs" RECORDS="$peers/adjusted-current/records"
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
ln -s "$peers/records.pb" "$out/records.pb"
if [[ -n ${BENCH_LOCK:-} ]]; then
    exec 9>"$BENCH_LOCK"
    flock -s 9
fi
for arm in base header both move; do
    case $arm in
        header) git apply "$data/../empty-header.patch" ;;
        both) git apply "$data/../move.patch" ;;
        move) git apply -R "$data/../empty-header.patch" ;;
    esac
    for layout in default single; do
        unset CARGO_PROFILE_RELEASE_CODEGEN_UNITS
        if [[ $layout == single ]]; then export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1; fi
        export CARGO_TARGET_DIR="$out/build-$layout-$arm"
        cargo build --locked --release --manifest-path bench/kernel/Cargo.toml --bins --features records
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$layout-$arm"
        cp "$CARGO_TARGET_DIR/release/records" "$out/records-$layout-$arm"
    done
done
git apply -R "$data/../move.patch"
git diff --quiet HEAD --
if [[ -n ${BENCH_LOCK:-} ]]; then flock -u 9; flock 9; fi
taskset -c "$cpu" python3 -B "$data/layouts.py" "$out" --capture
