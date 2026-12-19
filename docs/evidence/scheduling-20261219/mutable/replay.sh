#!/usr/bin/env bash
# From the repository root, use a new absolute output path and one available CPU.
set -euo pipefail
out=${1:?new absolute directory}
cpu=${2:-3}
[[ $out == /* && ! -e $out ]] || { echo "Choose a new absolute path" >&2; exit 1; }
data=$(cd "$(dirname "$0")" && pwd)
mkdir "$out"
git clone -q --local --no-checkout . "$out/source"
cd "$out/source"
git checkout --quiet --detach 81f6bf09dc4cdba57555f91159168395e1c0cc71
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
peers="$out/peers"
BUILD_ONLY=1 bash bench/kernel.sh "$peers"
# BUILD_ONLY stops before compare.py extracts the C mini descriptor.
python3 -B - "$peers" <<'PY'
from pathlib import Path
import re, sys
root = Path(sys.argv[1])
source = (root / "protos/batch.u.pb.rs").read_text()
(table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
(root / "table").write_bytes(table.encode())
PY
export BATCH_RS="$peers/adjusted-current/generated.rs" RECORDS="$peers/adjusted-current/records"

# Use one source path, changing only the assigned patch. Keep the targets
# separate to avoid reusing a library from a different source revision.
build() {
    local arm=$1
    export CARGO_TARGET_DIR="$out/build-$arm"
    for suffix in '' '-alloc'; do
        cargo build --locked --release --bins --manifest-path bench/kernel/Cargo.toml \
            --features "records${suffix:+,count}"
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$arm$suffix"
        cp "$CARGO_TARGET_DIR/release/records" "$out/records-$arm$suffix"
    done
}
replace() {
    python3 -B "$data/replacements.py" build "$out/replacements" "$peers" third_party/protobuf "$1"
}
build before
replace base
git apply "$data/fix.patch"
export CARGO_TARGET_DIR="$out/build-fix"
replace drop-test
git apply -R "$data/fix.patch"
git apply "$data/edit.patch"
build edit
git apply "$data/slot.patch"
build slot
replace current

for arm in edit slot; do
    taskset -c "$cpu" python3 -B "$data/screen.py" "$peers" "$out" "$arm" "$out/$arm-screen"
done
taskset -c "$cpu" python3 -B "$data/replacements.py" capture "$out/replacements"
python3 -B "$data/report.py" "$out/edit-screen"
python3 -B "$data/report.py" "$out/slot-screen" --joint
python3 -B "$data/report.py" "$out/replacements" --replacements
