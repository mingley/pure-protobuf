#!/usr/bin/env bash
# From the repository root, pass a new scratch directory and one free CPU.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?new absolute scratch directory}
cpu=${2:?CPU number}
: "${SX_GRPC_DIR:?absolute path to the pinned bench/grpc directory}"
[[ $out = /* && ! -e $out ]]
mkdir -p "$out/src"
base=02bdb9dc225729ac5deb47cb9ce645f902c709a7
trial=0a6dabd0d83ee60ab9e96b561a4b95dc9f20223f
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor bench/sx \
    tests/proof/codec_benchmark | tar -x -C "$out/src"
bash docs/evidence/sx-child-storage/prepare.sh "$out/tools"
sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$out/tools/build.sh"
sed -i 's/SX slice parse and full read/SX shared parse and full read/' "$out/tools/flame.py"
export CARGO_TARGET_DIR="$out/target" PYTHONDONTWRITEBYTECODE=1
for role in base trial; do
    if [[ $role == trial ]]; then
        git show "$trial:src/codegen/parse.rs" > "$out/src/src/codegen/parse.rs"
        if [[ ${WIDE:-0} = 1 ]]; then
            sed -i 's/!(cold.stored_hot(f) \&\& scalar_child(desc, f))/!scalar_child(desc, f)/' "$out/src/src/codegen/parse.rs"
        fi
    fi
    FLAGS=stock bash "$out/tools/build.sh" "$out/$role"
    python3 "$here/compare_windows.py" profile "$out" --role "$role"
done
python3 "$here/compare_windows.py" profile "$out" --role prost
for op in pair repeat; do
    taskset -c "$cpu" python3 "$here/compare_windows.py" "$op" "$out"
done
python3 "$here/compare_windows.py" replay "$out"
taskset -c "$cpu" python3 "$here/controls.py" run "$out"
taskset -c "$cpu" python3 "$here/recheck.py" run "$out"
