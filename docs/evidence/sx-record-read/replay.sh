#!/usr/bin/env bash
# From the repository root, pass a new scratch directory and one free CPU.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?new absolute scratch directory}
cpu=${2:?CPU number}
: "${SX_GRPC_DIR:?absolute path to the pinned bench/grpc directory}"
[[ $out = /* && ! -e $out ]]
mkdir -p "$out/src"
base=c1637bccf34338f8907bb07937c2f8c1c10655c4
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor bench/sx \
    tests/proof/codec_benchmark | tar -x -C "$out/src"
bash docs/evidence/sx-child-storage/prepare.sh "$out/tools"
sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$out/tools/build.sh"
sed -i 's/SX slice parse and full read/SX shared parse and full read/' "$out/tools/flame.py"
export CARGO_TARGET_DIR="$out/target" PYTHONDONTWRITEBYTECODE=1
for role in base trial; do
    if [[ $role == trial ]]; then
        patch -d "$out/src" --batch -p1 < "$here/cold.patch"
    fi
    FLAGS=stock bash "$out/tools/build.sh" "$out/$role"
    python3 docs/evidence/sx-child-windows/compare_windows.py profile "$out" --role "$role"
done
python3 docs/evidence/sx-child-windows/compare_windows.py profile "$out" --role prost
taskset -c "$cpu" python3 "$here/check.py" "$out"
