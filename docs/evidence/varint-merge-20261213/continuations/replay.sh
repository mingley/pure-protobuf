#!/usr/bin/env bash
# Replay the recorded data. With a scratch directory, rebuild one trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior=$(dirname "$here")
input="$prior/../merge-input-20261213"
scalar="$prior/../scalar-merge-20261213"

report() {
    python3 -B "$prior/check.py"
    python3 -B "$here/fresh.py"
}

if (( $# == 0 )); then
    for version in xor window; do
        echo "=== $version ==="
        (cd "$here/$version" && report)
    done
    exit
fi
if (( $# != 2 )); then echo "Usage: bash replay.sh [xor|window new-directory]" >&2; exit 2; fi
case "$1" in
    xor) blob=fe1113aab1089d90f4f22bf4ea95384d176f6080 ;;
    window) blob=e35cb07d56c9fb479e4b32640742bc52edb57927 ;;
    *) exit 2 ;;
esac
: "${REPEAT_CPU:?choose an allowed CPU other than the highest one}"
python3 -B - "$REPEAT_CPU" <<'PYTHON'
import os
import sys
cpus = os.sched_getaffinity(0)
if int(sys.argv[1]) not in cpus - {max(cpus)}:
    sys.exit("choose a second allowed CPU")
PYTHON
version=$1
mkdir -- "$2"
cd -- "$2"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2} CARGO_TARGET_DIR="$PWD/target"
base=ab8e90328d0eb94917cbb7e0f54b1aa5458f2f82
# PK-19f archived the same runtime and user schema. Keep one source path
# for both builds and both drivers, changing only the wire decoder.
git -C "$here" diff --exit-code 0c2fb0d8c891d4b93c25345d1049c52808105114 "$base" -- \
    ':(top)src' ':(top)tests/proof/codec_benchmark' ':(top)proto' ':(top)Cargo.toml' ':(top)Cargo.lock'
bash "$input/build.sh" copy
cp normal.time base.normal.time
cp shuffled.time base.shuffled.time
patch -s --batch --fuzz=0 src/src/wire.rs -o trial.rs < "$here/$version.patch"
test "$(git hash-object trial.rs)" = "$blob"
# Feed the archived source to the same width driver used in PK-19b.
sed -e "s/^base=.*/base=$base/" \
    -e '/^        git .*show .*src\/wire.rs/c\        cp "$2" src/src/wire.rs' \
    "$prior/build.sh" > widths.sh
sed -e 's/typed merge of six implicit scalars/wire merge of a four-byte int64/' \
    -e 's/pbrs typed 6/pbrs width 4/' "$scalar/profile.sh" > profile.sh
for build in base trial; do
    bash -c 'source widths.sh' "$prior/build.sh" "$build" trial.rs
    bash -c 'source profile.sh' "$scalar/profile.sh" "$build"
    python3 -B "$prior/check.py" --capture "$build"
done
cmp src/src/wire.rs trial.rs
python3 -B "$prior/check.py" --capture paired
taskset -c "$REPEAT_CPU" python3 -B "$prior/check.py" --capture long
gzip -n -9 paired.csv long.csv
probe=(cargo rustc --locked --release --manifest-path src/tests/proof/codec_benchmark/Cargo.toml --bin probe)
"${probe[@]}"
cp target/release/probe trial.normal.time
"${probe[@]}" -- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73'
cp target/release/probe trial.shuffled.time
python3 -B "$here/fresh.py" "$REPEAT_CPU" > fresh.log
report
