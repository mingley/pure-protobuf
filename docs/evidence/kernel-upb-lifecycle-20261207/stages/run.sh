#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "usage: bash run.sh REPO PBRS_CRATE LIBLIBUPB_A WORK_DIR CPU_OR_verify" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
base=$(dirname "$here")
root=$(realpath "$1")
crate=$(realpath "$2")
archive=$(realpath "$3")
mkdir -p "$4"
work=$(realpath "$4")
mode=$5
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
headers=${UPB_HEADERS:-$(python3 - <<'PY'
import os
from pathlib import Path
home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
print(next((home/"registry/src").glob("*/protobuf-4.35.1-release/libupb/upb/upb.h")).parents[1])
PY
)}
headers=$(realpath "$headers")
bash "$base/replay.sh" "$root" "$crate" "$archive" "$work/probe" verify
cd "$work/probe"
cp "$base/peer.c" peer.c
git apply --unidiff-zero "$here/stage-probe.patch"
cc_obj() {
    cc -O3 -DNDEBUG -std=c99 -isystem "$headers" -isystem "$headers/third_party/utf8_range" -c "$1" -o "$2"
}
cc_obj peer.c lib/peer.o
ar crs lib/libprobe.a lib/peer.o
build_timing() {
    cargo +1.100.0 build --release --locked --bin pbrs-kernel-lifecycle
    cp "$CARGO_TARGET_DIR/release/pbrs-kernel-lifecycle" "$work/$1"
    "$work/$1" verify
}
build_timing frozen
mkdir "$work/current-src"
git -C "$root" archive 23a18100a229b6b1d7bae2bee8b55adcd7c20e96 Cargo.toml Cargo.lock README.md src build.rs \
    clippy.toml rustfmt.toml vendor/google/conformance_fds.bin protobuf-tonic pbrs-grpc examples |
    tar -x -C "$work/current-src"
sed -i 's#path="pbrs-0.2.4"#path="../current-src"#' Cargo.toml
build_timing current
cc_obj "$here/meter.c" lib/meter.o
ar crs lib/libmeter.a lib/meter.o
mkdir -p src/bin
python3 - "$here/meter.rs" <<'PY'
import sys
from pathlib import Path
source = Path("src/main.rs").read_text().split("fn main()")[0]
source = source.replace('"cases.rs"', '"../cases.rs"').replace('"../wire.bin"', '"../../wire.bin"')
Path("src/bin/meter.rs").write_text(source + Path(sys.argv[1]).read_text())
PY
cargo +1.100.0 build --release --locked --bin meter
"$CARGO_TARGET_DIR/release/meter" > "$work/allocations.csv"
python3 "$here/check_counts.py" "$work/allocations.csv"
if [[ "$mode" != verify ]]; then
    for round in a b; do
        for version in frozen current; do
            file="$work/$version-$round.csv"
            taskset -c "$mode" "$work/$version" > "$file"
            python3 "$here/summary.py" "$file"
        done
    done
fi
