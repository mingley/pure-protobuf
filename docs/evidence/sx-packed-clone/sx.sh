#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git rev-parse --show-toplevel)
out=${1:?scratch directory}
rev=eaf949585894c93a9e59e15edda4955ecea49b23
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
: "${SX_GRPC_DIR:?path to the SX grpc benchmark}"
case "$2" in
    base)
        mkdir -p "$out/src"
        git archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor bench/sx tests/proof/codec_benchmark |tar -x -C "$out/src"
        bash "$root/docs/evidence/sx-child-storage/prepare.sh" "$out/sxtools"
        sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$out/sxtools/build.sh"
        python3 -B "$here/sxclone.py" "$out/sxtools/probe.rs" ;;
    trial)
        test -x "$out/base/time" && test ! -e "$out/trial"
        patch --fuzz=0 --batch -d "$out/src" -p1 -i "$here/clone.patch" ;;
    *) exit 2;;
esac
FLAGS=stock bash "$out/sxtools/build.sh" "$out/$2"
(cd "$out" && sha256sum src/src/packed.rs "$2/time" "$2/count" target/large-probe/src/main.rs src/bench/sx/Cargo.lock > "$2.sha256")
