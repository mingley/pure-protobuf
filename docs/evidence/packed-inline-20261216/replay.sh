#!/usr/bin/env bash
# Read the saved results, or supply an unused directory for both builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
suite="$here/../packed-split-20261216"
export PYTHONPATH="$suite"
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B results.py
    python3 -B times.py
    (cd full && python3 -B ../crossover.py)
    exit
fi
repo=$(git -C "$here" rev-parse --show-toplevel)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
mkdir "$1"
cd "$1"
cp "$here"/{prepare-full.sh,screen.sh,suite.rs,suite.sh} .
bash "$here/prepare.sh" "$repo"
for arm in base natural; do
    if [[ "$arm" == natural ]]; then
        (cd src && patch -p1 < "$here/natural.patch")
    fi
    for mode in time alloc; do
        bash build.sh "$arm.$mode"
    done
    main=$(find target/release/build/pbrs-codec-proof -path '*/out/pbrs/codec_cases.rs' | sort | head -1)
    cp "$main" "$arm-generated.rs"
    size -A "$arm.time" >"$arm.size"
    bash screen.sh "$arm"
done
for arm in base natural; do
    bash suite.sh "$arm"
done
ln -s natural.time new.time
ln -s natural.alloc new.alloc
python3 -B "$here/times.py" --capture
bash "$here/full.sh" "$repo"
python3 -B "$here/results.py" --capture
python3 -B "$here/assembly.py" base.time natural.time full/base.time full/natural.time
(cd full && python3 -B "$here/crossover.py" --capture)
