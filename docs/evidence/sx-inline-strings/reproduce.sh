#!/usr/bin/env bash
# Run from the repository root with the pinned SX inputs and two available CPUs.
set -euo pipefail
out=${1:?new absolute scratch directory}
cpu=${2:?primary CPU number}
other=${3:?second CPU number}
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned bench/grpc directory}"
[[ $out = /* && ! -e $out && $cpu != "$other" ]]
here=$(cd "$(dirname "$0")" && pwd)
base=07998ad9189f249d41fb284111f272834686ad74
trial=f85ece5f82dd6b1b2a0d1b92e7ff75f238510646
mkdir -p "$out/src"
bash docs/evidence/sx-child-storage/prepare.sh "$out/tools"
sed -i 's;^repo=.*;repo=$(cd "$here"/../src \&\& pwd);' "$out/tools/build.sh"
sed -i 's/SX slice parse and full read/SX shared parse and full read/' "$out/tools/flame.py"
export CARGO_TARGET_DIR="$out/target" PYTHONDONTWRITEBYTECODE=1
measure=docs/evidence/sx-child-windows/compare_windows.py
for role in base trial; do
    git archive "${!role}" Cargo.toml Cargo.lock README.md build.rs src proto vendor bench/sx \
        tests/proof/codec_benchmark | tar -x -C "$out/src"
    # Cargo may otherwise treat an extracted older revision as up to date.
    touch "$out/src/src/lib.rs" "$out/src/src/codegen/parse.rs"
    FLAGS=stock bash "$out/tools/build.sh" "$out/$role"
    python3 "$measure" profile "$out" --role "$role"
done
python3 "$measure" profile "$out" --role prost
cat /sys/fs/cgroup/cpu.stat > "$out/pre"
taskset -c "$cpu" python3 "$measure" pair "$out"
cat /sys/fs/cgroup/cpu.stat > "$out/post"
taskset -c "$cpu" python3 "$here/check.py" "$out"
cat /sys/fs/cgroup/cpu.stat > "$out/final"
taskset -c "$other" python3 "$here/sparse.py" "$out" cpu1
taskset -c "$cpu" python3 "$here/sparse.py" "$out" cpu2
cat /sys/fs/cgroup/cpu.stat > "$out/extended"
