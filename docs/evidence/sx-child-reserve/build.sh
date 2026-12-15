#!/usr/bin/env bash
# Build in an empty directory. No edits or regeneration in the checkout.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${1:?absolute path to a new scratch directory}
[[ $work = /* && ! -e "$work" ]]
mkdir -p "$work/src"
base=679f831bb1761be1769208ab9ce3053bc3cf3737
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor bench/sx \
    tests/proof/codec_benchmark | tar -x -C "$work/src"
export CARGO_TARGET_DIR="$work/target"
bash docs/evidence/sx-child-storage/prepare.sh "$work/tools"
sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$work/tools/build.sh"
python3 -B "$here/measure_runs.py" fixtures "$work"
for role in base trial; do
    if [[ $role = trial ]]; then
        (cd "$work/src" && python3 -B "$here/trial.py")
    fi
    FLAGS=stock EXES='time count' bash "$work/tools/build.sh" "$work/$role"
    bash "$here/check.sh" "$work" "$role"
    # Check both binaries. Reusing a stale build would erase the difference.
    want='15 2104 1'
    if [[ $role = trial ]]; then want='14 1544 1'; fi
    for path in "$role" "check-$role"; do
        got=$("$work/$path/count" "$SX_GRPC_DIR/codec/data" nested slice-drop 1 pbrs)
        [[ "$got" = "$want" ]] || { echo "$path expected $want, got $got" >&2; exit 1; }
    done
done
(cd "$work" && sha256sum {base,trial}/{time,count} check-{base,trial}/count >hashes.txt)
