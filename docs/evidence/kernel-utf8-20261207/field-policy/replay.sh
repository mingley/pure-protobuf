#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
out=$(mktemp -d)
export CARGO_TARGET_DIR="$out/target"
export CARGO_BUILD_JOBS=1
for arm in stock candidate; do
    rev=d42169f4647127eea87e0ec180610470aba4e222
    if [[ $arm == candidate ]]; then rev=33901a6f3ac77be00c52ca1853caa2cbdd6f39ab; fi
    mkdir "$out/$arm"
    git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src vendor proto \
        pbrs-grpc protobuf-tonic examples | tar -x -C "$out/$arm"
done
echo "Results in $out"
cd "$out"
python3 -B "$here/../mixed-ownership/typed.py" --evidence "$here/.." \
    --stock "$out/stock" --prototype "$out/candidate" --output "$out/results"
python3 -B "$here/wire.py" > results/wire.csv
cmp "$here/wire.csv" results/wire.csv
cmp "$here/typed.csv" results/typed.csv
mkdir -p results/prototype/src/bin
cp "$here/ownership-candidate.rs" results/prototype/src/bin/ownership.rs
cargo run --locked --quiet --manifest-path results/prototype/Cargo.toml --bin ownership
