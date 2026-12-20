#!/usr/bin/env bash
# Run at repository root. Nothing is built in the current checkout.
set -euo pipefail
dest=${1:?new absolute directory}
[[ $dest = /* && ! -e $dest ]]
dir=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$dest"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
for arm in before after; do
    tree="$dest/$arm-src"
    mkdir "$tree"
    git archive 6e42f436ff8325c8b00c3949582cc924ff0cfa15 | tar -x -C "$tree"
    (
        cd "$tree"
        patch -p1 --batch --fuzz=0 < "$dir/regression.patch"
        if [[ $arm = after ]]; then
            patch -p1 --batch --fuzz=0 < "$dir/trial.patch"
        fi
        CARGO_TARGET_DIR="$dest/peer-target" CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 \
            cargo build --locked --release --manifest-path rpc-bench/Cargo.toml
        cp "$dest/peer-target/release/rpc-bench" "$dest/$arm-peer"
        cat "$dir/probe.rs" >> pbrs-grpc/src/h2_backend/codec/framed_read.rs
        export CARGO_TARGET_DIR="$dest/test-target"
        cargo test --release --locked --lib -p pbrs-grpc --no-run --message-format=json \
            > "$dest/$arm.jsonl"
        python3 - "$dest" "$arm" <<'PY'
import json, shutil, sys
from pathlib import Path
dest, arm = Path(sys.argv[1]), sys.argv[2]
with (dest / (arm + ".jsonl")).open() as f:
    test, = [row["executable"] for row in map(json.loads, f)
             if row.get("executable") and row["target"]["name"] == "pbrs_grpc"]
shutil.copy(test, dest / arm)
PY
    )
done
sha256sum "$dest"/{before,after}{,-peer}
