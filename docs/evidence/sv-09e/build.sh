#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
out=$1
[[ "$out" =~ ^[a-z0-9_-]+$ && "$out" != src ]]
sha256sum --check inputs.sha256
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$here/target"}
export CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
mkdir -p "$out"
cd src
for mode in ${MODES:-count time}; do
    {
        echo '#![allow(unsafe_code,missing_docs,reason="diagnostic reuses proof allocator and clock")]'
        cat "$here/probe.rs" "$here/live.rs"
        echo
        if [[ "$mode" == count ]]; then
            sed -n '/^mod count {/,/^fn sum(/{ /^fn sum(/!p; }' tests/proof/codec_benchmark/src/main.rs | sed '/^#\[cfg(feature = "allocations")\]/d'
        elif [[ "$mode" == time ]]; then
            echo 'mod count {pub fn start(){} pub fn stop()->(u64,u64){(0,0)}}'
            sed -n '/^fn cpu_ns(/,/^}/p' tests/proof/codec_benchmark/src/main.rs
        else
            exit 1
        fi
    } >pbrs-grpc/src/bin/prep-srv.rs
    cargo build --offline --locked -p pbrs-grpc --release --features prost --bin prep-srv
    cp "$CARGO_TARGET_DIR/release/prep-srv" "$here/$out/$mode"
    (cd "$here" && sha256sum "$out/$mode" src/pbrs-grpc/src/bin/prep-srv.rs > "$out/$mode.sha256")
done
sha256sum pbrs-grpc/src/server/{deadline,dispatch,router,rpc}.rs pbrs-grpc/src/client/streaming.rs Cargo.lock > "$here/$out/source.sha256"
