#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rev=a332b64237f135a716f9e9af3102ce1a24ef0b25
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
prior="$PWD/docs/evidence/sx-packed-cached-write"
cp "$prior/probe.rs" "$out/app/src/main.rs"
cp "$prior/probe.lock" "$out/app/Cargo.lock"
sed 's/^roles = .*/roles = ("base", "explicit", "direct", "mixed")/' "$prior/measure.py" > "$out/measure.py"
for role in base explicit direct mixed; do
    git show "$rev:src/packed.rs" > "$out/src/src/packed.rs"
    if [[ $role != base ]]; then
        patch --fuzz=0 --batch -d "$out/src" -p1 -i "$prior/private.patch"
        patch --fuzz=0 --batch -d "$out/src" -p1 -i "$here/$role.patch"
    fi
    cp "$out/src/src/packed.rs" "$out/$role.rs"
    if [[ ${2:-} == --sources-only ]]; then continue; fi
    bash "$prior/build.sh" "$out" "$role"
    python3 -B "$out/measure.py" "$out" "$role"
    diff -u "$here/$role.jsonl" "$out/$role.jsonl"
done
(cd "$out" && sha256sum -c "$here/inputs.sha256")
if [[ ${2:-} != --sources-only ]]; then
    python3 -B "$here/check.py" "$out"
fi
