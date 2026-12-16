#!/usr/bin/env bash
# Run from the repository root with a fresh output directory.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass a fresh directory}
mkdir "$out"
out=$(cd "$out" && pwd)
mkdir "$out/src"
files=(Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc proto rpc-bench
       protobuf-tonic examples/greeter examples/axum-cohost examples/tonic-ports)
git archive eaf949585894c93a9e59e15edda4955ecea49b23 "${files[@]}" | tar -xf - -C "$out/src"
git -C "$out/src" apply --check "$d/first.patch"
bash "$d/socket.sh" "$out"
if [[ ${2:-} == --prepare ]]; then exit 0; fi
if [[ -n ${RX10R_CLIENT:-} ]]; then
    # Reuse the exact previously measured RX-10o stock client if available.
    cp "$RX10R_CLIENT" "$out/client"
    (cd "$out" && echo "5c5d9ca9ce0cbbfe48cbe386cd48ea3509bc80dcc05adeb2ca080a01cb803382  client" | sha256sum -c -)
else
    mkdir "$out/client-src"
    git archive 525860a3da24bd3d6e6dfd247827aec976c593e3 "${files[@]}" | tar -xf - -C "$out/client-src"
    RUSTUP_TOOLCHAIN=1.100.0 CARGO_TARGET_DIR="$out/client-target" CARGO_BUILD_JOBS=1 \
        cargo build --offline --locked --release --no-default-features --manifest-path "$out/client-src/rpc-bench/Cargo.toml"
    cp "$out/client-target/release/rpc-bench" "$out/client"
fi
bash "$d/arm.sh" "$out" base
git -C "$out/src" apply "$d/first.patch"
bash "$d/arm.sh" "$out" trial
(cd "$out" && sha256sum base trial client writes.so)
