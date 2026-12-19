#!/usr/bin/env bash
# Start at the repository root with a fresh output directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(mktemp -d)
echo "Results in $root"
git worktree add --detach "$root/src" 6d02173e8429da98837f8d8410b2c161e6b2b9ea
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export CARGO_TARGET_DIR="$root/target"
files="$here/../starts"
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
core=${CORE:-3}
cd "$root/src"
build() {
    local name=$1
    shift
    touch tests/proof/codec_benchmark/src/main.rs
    cargo build --release --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml "$@" \
        2>&1 | tee "$dest/$name.log"
    grep -F 'Compiling pbrs-codec-proof ' "$dest/$name.log"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$dest/$name"
}

for arm in before first shared; do
    dest="$root/$arm"
    mkdir "$dest"
    flock 9
    name=view
    control=trial
    if [[ $arm == before ]]; then
        name=before
        control=before
    else
        git apply "$here/trial.patch"
        if [[ $arm == shared ]]; then git apply "$here/shared.patch"; fi
        PBRS_VARINT_BULK_N=500000 cargo test --locked -p pbrs --lib --test repeated_storage -- --test-threads=1
        cargo clippy --locked -p pbrs --lib -- -D warnings
        cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi --lib
    fi
    touch src/wire.rs src/packed.rs
    build "$name-cpu"
    grep -F 'Compiling pbrs ' "$dest/$name-cpu.log"
    build "$name-counts" --features allocations
    git apply "$here/../view/visits.patch"
    build "$name-visits"
    git apply -R "$here/../view/visits.patch"
    git apply "$files/controls.patch"
    build "control-$control"
    git apply -R "$files/controls.patch"
    if [[ $arm == shared ]]; then git apply -R "$here/shared.patch"; fi
    if [[ $arm != before ]]; then git apply -R "$here/trial.patch"; fi
    git diff --quiet HEAD --
    flock -u 9
    if [[ $arm == before ]]; then continue; fi
    cp "$root/before/"{before-cpu,before-counts,before-visits,control-before} "$dest/"
    (cd "$dest"; sha256sum {before,view}-{cpu,counts,visits} > binaries.sha256; sha256sum control-{before,trial} > controls.sha256)
    flock 9
    taskset -c "$core" python3 -B "$files/controls.py" "$dest" --measure > "$dest/controls.md"
    taskset -c "$core" python3 -B "$here/../view/counts.py" --same-allocations \
        "$dest/before-counts" "$dest/view-counts" --out "$dest"
    taskset -c "$core" python3 -B "$here/../view/visits.py" "$dest" --capture > "$dest/visits.md"
    for suite in packed shuffled; do
        taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
            --pairs 8 --samples 2 --seed 271027 --shipping "$dest/view-cpu" --allocations "$dest/view-counts" \
            --before "$dest/before-cpu" "$dest/before-counts" --output "$dest/$suite"
        cp "$dest/$suite/samples.csv" "$dest/$suite.csv"
        python3 -B bench/tables.py "$suite" "$dest/$suite.csv" --blocks 8 --cases >> "$dest/cases.md"
    done
    flock -u 9
done
dest="$root/expanded"
mkdir "$dest"
flock 9
git apply "$here/trial.patch"
git apply "$here/inline.patch"
touch src/wire.rs src/packed.rs
build view-cpu
git apply -R "$here/inline.patch"
git apply -R "$here/trial.patch"
git diff --quiet HEAD --
python3 -B "$here/masks.py" "$root"/{first,expanded,shared}/view-cpu > "$root/masks.txt"
flock -u 9
