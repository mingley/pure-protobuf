#!/usr/bin/env bash
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?path prepared by CL-09l}
arm=${2:?base or candidate}
[[ "$out" == /* && "$arm" =~ ^(base|candidate)$ ]]
cd "$out"
test ! -e src/.git
test "$(cat source.txt)" = eaf949585894c93a9e59e15edda4955ecea49b23
if [[ ! -e original.rs ]]; then
    sha256sum -c inputs.sha256
    cp probe.rs original.rs
fi
cp original.rs probe.rs
sha256sum -c inputs.sha256
git apply "$d/pilot.patch"
cp base.rs src/pbrs-grpc/src/client/call.rs
if [[ $arm == candidate ]]; then (cd src && git apply ../watcher.patch); fi
export CARGO_TARGET_DIR=${TARGET:-"$out/target"} MODE=time RUSTUP_TOOLCHAIN=1.100.0
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
bash build.sh "$arm"
sha256sum "$arm/time" src/pbrs-grpc/src/client/call.rs src/pbrs-grpc/src/bin/prep-srv.rs > "$arm/time.sha256"
