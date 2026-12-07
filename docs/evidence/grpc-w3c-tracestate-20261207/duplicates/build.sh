#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 2 ]]; then
    echo 'usage: bash build.sh CHECKOUT NEW_WORK' >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(realpath "$1")
mkdir -- "$2"
work=$(realpath "$2")
mkdir -p "$work/src/bin"
cp "$here/probe.rs" "$work/src/bin/fields.rs"
cp "$here/heap.rs" "$work/src/bin/heap.rs"
cp "$here/../grpcio-native/native.rs" "$work/src/bin/server.rs"
cp "$repo/Cargo.lock" "$work/Cargo.lock"
python3 - "$repo" "$work" <<'PY'
from pathlib import Path
import json, sys
repo, work = map(Path, sys.argv[1:])
(work / "Cargo.toml").write_text(
    '[workspace]\n[package]\nname="w3c-duplicates"\nversion="0.0.0"\nedition="2024"\n'
    '[dependencies]\npbrs-grpc={path=' + json.dumps(str(repo / "pbrs-grpc")) + ',features=["otel"]}\n'
    'opentelemetry={version="=0.31.0",default-features=false,features=["trace","metrics"]}\n'
    'tokio={version="1",features=["rt","macros","sync","net"]}\n')
PY
# The new standalone package has to appear in its copied lockfile.
cargo tree --offline --manifest-path "$work/Cargo.toml" --depth 0 >/dev/null
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
for program in fields heap server; do
    opt=3
    if [[ $program == server ]]; then opt=0; fi
    cargo rustc --offline --locked --manifest-path "$work/Cargo.toml" --bin "$program" -- \
        -C "opt-level=$opt" -C debuginfo=0 -C strip=symbols
    cp "$CARGO_TARGET_DIR/debug/$program" "$work/$program"
done
protoc -I "$repo/pbrs-grpc/proto" --python_out="$work" hello.proto
