#!/usr/bin/env bash
# From the repository root. Rust 1.100.0, cached dependencies, protoc 35.1.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
pin=525860a3da24bd3d6e6dfd247827aec976c593e3
out=${1:?Pass a fresh output directory}
mkdir -p "$out"
out=$(cd "$out" && pwd)
for name in stock-src obs-src socket.c socket.so stock obs; do
    if test -e "$out/$name"; then echo "Already exists: $out/$name" >&2; exit 1; fi
done
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$out/target"}
mkdir "$out/stock-src"
git archive "$pin" Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc proto rpc-bench \
    protobuf-tonic examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/stock-src"
python3 -B "$d/prepare_pair.py" "$out/obs-src"
# Keep RX-10k's fixture guards and allow the same test with the Tonic transport.
sed 's/!strcmp(argv\[i\], "--transport=native")/& || !strcmp(argv[i], "--transport=tonic")/' \
    docs/evidence/rx-10k/socket.c > "$out/socket.c"
grep -q -- '--transport=tonic' "$out/socket.c"
cc -O2 -Wall -Wextra -Werror -fPIC -shared -pthread "$out/socket.c" -o "$out/socket.so"
for arm in stock obs; do
    cargo build --offline --locked --release --no-default-features \
        --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
sha256sum "$out/stock" "$out/obs" "$out/socket.so"
