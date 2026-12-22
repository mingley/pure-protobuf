#!/usr/bin/env bash
# From the repository root, pass a fresh absolute output directory on Linux.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?choose a new absolute output path}
[[ "$out" == /* && ! -e "$out" ]]
mkdir -p "$out"
base=44a9faae56fb6ea95b30c313eb685698d9f66859
export CARGO_TARGET_DIR="$out/build" CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
exec 9>"$PBRS_BENCH_LOCK"
flock -s 9
while read -r role revision tree; do
    git worktree add --detach "$out/$role" "$base"
    (
        cd "$out/$role"
        if [[ $role != base ]]; then
            gzip -dc "$here/$role.patch.gz" | git apply --index
        fi
        test "$(git write-tree --prefix=pbrs-grpc/)" = "$tree"
        echo "$role reproduces the pbrs-grpc tree from $revision"
        cargo build --locked --release --manifest-path rpc-bench/Cargo.toml
        cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$role.bin"
    )
done < "$here/trees.txt"
flock -u 9
python3 -B "$here/matrix.py" "$out/windows" --measure \
    "$out/base.bin" "$out/readers.bin" "$out/accept.bin" "$out/trailers.bin" "$out/spacing.bin"
python3 -B "$here/matrix.py" "$out/windows" --archive "$out/samples.jsonl.gz" > "$out/cases.md"
