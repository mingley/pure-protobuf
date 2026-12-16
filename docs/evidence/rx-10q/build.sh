#!/usr/bin/env bash
# From repository root with a fresh output directory.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass a fresh output directory}
[[ $# == 1 || ( $# == 2 && $2 == --prepare ) ]]
mkdir "$out"
out=$(cd "$out" && pwd)
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$out/target"}

pin=525860a3da24bd3d6e6dfd247827aec976c593e3
mkdir "$out/stock-src"
git archive "$pin" Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc proto rpc-bench \
    protobuf-tonic examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/stock-src"
python3 -B "$d/prepare_channels.py" "$out/obs-src"
# RX-10o's identical loopback guards and frame parser on both transports.
sed 's/!strcmp(argv\[i\], "--transport=native")/& || !strcmp(argv[i], "--transport=tonic")/' \
    docs/evidence/rx-10k/socket.c > "$out/socket.c"
grep -q -- '--transport=tonic' "$out/socket.c"
cc -O2 -Wall -Wextra -Werror -fPIC -shared -pthread "$out/socket.c" -o "$out/socket.so"
if [[ ${2:-} == --prepare ]]; then exit 0; fi

for arm in stock obs; do
    cargo build --offline --locked --release --no-default-features \
        --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
sha256sum "$out/stock" "$out/obs" "$out/socket.so"
