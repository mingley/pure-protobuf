#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rev=3e860a7296937750d72f52c1d247d3cf78fe3ed6
out=${1:?pass an empty absolute scratch directory}
[[ $out == /* && ! -e $out/src ]]
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
mkdir -p "$out/src" "$out/app/src"
git archive "$rev" Cargo.toml Cargo.lock README.md build.rs src | tar -x -C "$out/src"
cat > "$out/app/Cargo.toml" <<'TOML'
[package]
name="cache-width"
version="0.0.0"
edition="2024"
[workspace]
[dependencies]
pbrs={path="../src", default-features=false,features=["std"]}
[profile.release]
opt-level=3
lto="fat"
codegen-units=1
panic="abort"
TOML
cp "$here/probe.rs" "$out/app/src/main.rs"
cp "$here/probe.lock" "$out/app/Cargo.lock"
prior="$PWD/docs/evidence/sx-packed-write-traffic"
for role in base held inline private; do
    case "$role" in
        held) patch --fuzz=0 --batch -d "$out/src" -p1 -i "$prior/edit.patch" ;;
        inline) patch --fuzz=0 --batch -d "$out/src" -p1 -i "$here/inline.patch" ;;
        private)
            git show "$rev:src/packed.rs" > "$out/src/src/packed.rs"
            patch --fuzz=0 --batch -d "$out/src" -p1 -i "$here/private.patch" ;;
    esac
    bash "$here/build.sh" "$out" "$role"
    python3 -B "$here/measure.py" "$out" "$role"
done
python3 -B "$here/measure.py" "$out"
bash "$here/alloc.sh" "$out" private
patch --fuzz=0 --batch -R -d "$out/src" -p1 -i "$here/private.patch"
bash "$here/alloc.sh" "$out" base
for role in base private; do
    cmp "$here/$role-alloc.txt" "$out/$role-alloc.txt"
done
