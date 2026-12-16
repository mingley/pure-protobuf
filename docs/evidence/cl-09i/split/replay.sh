#!/usr/bin/env bash
# Run from the repository root. With no arguments this checks the saved samples.
set -euo pipefail
d=$PWD/docs/evidence/cl-09i
split=$d/split
if [[ $# == 0 ]]; then
    for arm in wrapper pin; do
        python3 -B "$d/control.py" "$split/tls-$arm" --rebuilt
    done
    exit
fi

rev=b4c4ea10127cd63f580805c17abc98e2726a3b96
out=$1
[[ $out == /* && ! -e $out ]]
mkdir -p "$out/src"
git archive "$rev" Cargo.toml Cargo.lock README.md bench/sx/client build.rs \
    examples pbrs-grpc proto protobuf-tonic rpc-bench src vendor \
    tests/proof/codec_benchmark/src/main.rs | tar -xf - -C "$out/src"
bash "$d/add-probe.sh" "$out/src"
export CARGO_TARGET_DIR="$out/build" RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
file=pbrs-grpc/src/client/unary.rs
for arm in base wrapper pin; do
    git show "$rev:$file" > "$out/src/$file"
    if [[ $arm != base ]]; then
        (cd "$out/src" && git apply "$split/$arm.patch")
    fi
    for bin in client-pbrs unpolled; do
        (cd "$out/src" && cargo build --release --locked --offline \
            --manifest-path bench/sx/client/Cargo.toml --bin "$bin")
        cp "$CARGO_TARGET_DIR/release/$bin" "$out/$arm.$bin"
    done
    python3 -B "$d/layout.py" "$out/$arm.client-pbrs" | tee "$out/$arm.layout"
    "$out/$arm.unpolled" "$SX_GRPC_DIR/codec/data/small.pb" | tee "$out/$arm.size"
    cmp "$out/$arm.size" "$split/$arm.size"
done
for arm in wrapper pin; do
    python3 -B "$d/control.py" "$out/tls-$arm" --rebuilt \
        --capture "$out/base.client-pbrs" "$out/$arm.client-pbrs"
done
