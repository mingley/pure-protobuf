#!/usr/bin/env bash
# Rebuild the instrumented consumers in disposable worktrees.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
work=${1:?pass an empty absolute scratch directory}
: "${SX_GRPC_DIR:?absolute path to pinned bench/grpc}" "${GRPC_BENCH_ROOT:?build the locked Prost driver first}"
[[ "$work" == /* && "$SX_GRPC_DIR" == /* && "$GRPC_BENCH_ROOT" == /* ]]
mkdir "$work/public" "$work/base" "$work/trial"
mkdir "$work/public/bin"
cp "$GRPC_BENCH_ROOT/bin/codec-prost" "$work/public/bin/"
export CARGO_TARGET_DIR="$work/target"
bash docs/evidence/sx-record-edit/prepare.sh "$work"
for role in base trial split inline15 inline16; do
    rev=a57d2fc25798e7053934999a6019b4b9f680f5d4
    if [[ $role == base ]]; then rev=822d61a35965a193c9811803dd456b3894754e46; fi
    git worktree add --detach "$work/src-$role" "$rev"
    (
        cd "$work/src-$role"
        if [[ $role != base ]]; then git apply --index "$study/short.patch"; fi
        if [[ $role == split || $role == inline16 ]]; then git apply --index "$study/explicit.patch"; fi
        if [[ $role == inline* ]]; then
            sed -i '/^    pub fn packed_bytes(\&self)/i\    #[inline(always)]' src/packed.rs
        fi
        if [[ $role == base || $role == trial ]]; then
            cargo build --locked --release --manifest-path bench/sx/Cargo.toml
            cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$work/$role/"
            "$work/$role/codec-pbrs" "$SX_GRPC_DIR/codec/data" --check
        fi
        bash "$work/build.sh" "$work/$role"
        if [[ $role != inline* ]]; then
            bash "$study/storage.sh" > "$work/$role-storage.csv"
        fi
    )
    (
        cd "$work"
        python3 -B "$study/profile.py" "$role" pbrs
        cp "$role/pbrs.json" "$role.json"
        cp "$role/pbrs-alloc.json" "$role-alloc.json"
        python3 -B flame.py "$role/pbrs-write.cg"
    )
done
(
    cd "$work"
    python3 -B "$study/profile.py" base prost
    cp base/prost{,-alloc}.json .
    python3 -B "$study/calls.py" > calls.json
    python3 -B "$study/compare.py" .
    cp trial/codec-pbrs public/bin/
)
