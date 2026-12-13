#!/usr/bin/env bash
# Run inside the directory prepared by build.sh. These are diagnostic builds.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
old=3464bb2b7a797b526e9598e5a769aca51a2ef556
grouped=5a5ccbecf0d93ff9681fe27def02e65bdf547c62
test -e current.0
git -C "$repo" show "$old":src/dynamic.rs > old.rs
git -C "$repo" show "$grouped":src/dynamic.rs > grouped.rs
python3 -B "$study/factor.py" old.rs grouped.rs
target=probe/pbrs-0.2.4
git -C "$repo" archive "$old" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C "$target"
export CARGO_INCREMENTAL=0
for debug in 1 0; do
    export CARGO_PROFILE_RELEASE_DEBUG=$debug CARGO_TARGET_DIR="$PWD/target-$debug"
    for label in size emit; do
        cp "$label.rs" "$target/src/dynamic.rs"
        cargo build --locked --release --manifest-path probe/Cargo.toml
        cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.$debug"
        if [[ "$debug" == 1 ]]; then
            cargo build --locked --release --manifest-path probe/Cargo.toml --features measure-alloc
            cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.alloc"
        fi
    done
done
git -C "$repo" archive ddafbf05939a39c8a11a6ec62e10a7c5af3af55b Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C "$target"
touch "$target/src/dynamic.rs"
