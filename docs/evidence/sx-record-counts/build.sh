#!/usr/bin/env bash
# Build an isolated copy of the SX consumer with the proof allocator.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git rev-parse --show-toplevel)
cd "$repo"
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned bench/grpc checkout}"
: "${CARGO_TARGET_DIR:?use an absolute temporary target directory}"
out=${1:?pass an absolute output directory}
[[ $out == /* && $CARGO_TARGET_DIR == /* && $SX_GRPC_DIR == /* ]]
(cd "$SX_GRPC_DIR" && sha256sum -c "$repo/bench/sx/fixtures.sha256")
app="$CARGO_TARGET_DIR/record-probe"
mkdir -p "$out" "$app/src"
cp bench/sx/{Cargo.lock,Cargo.toml,build.rs} "$app"
python3 -B - "$app" <<'PY'
from pathlib import Path
import json, sys
app = Path(sys.argv[1])
p = app / 'Cargo.toml'
s = p.read_text().replace('"../.."', json.dumps(str(Path.cwd())))
p.write_text(s.replace('[dependencies]', '[features]\nallocations = []\n\n[dependencies]\nlibc = "0.2"'))
p = app / 'Cargo.lock'
p.write_text(p.read_text().replace('name = "codec-pbrs"\nversion = "0.0.0"\ndependencies = [',
                                  'name = "codec-pbrs"\nversion = "0.0.0"\ndependencies = [\n "libc",'))
PY
{
    sed '/time::{Duration, Instant}/d; /^fn batch(/,$d' bench/sx/src/main.rs
    sed -n '/^fn check</,/^fn packed</{ /^fn packed</!p; }' bench/sx/src/main.rs
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/!p; }' tests/proof/codec_benchmark/src/main.rs | sed '/^fn cpu_ns/i #[cfg(not(feature = "allocations"))]'
    cat "$here/probe.rs"
} > "$app/src/main.rs"
args=(--locked --release --manifest-path "$app/Cargo.toml")
for exe in time count; do
    if [[ $exe == count ]]; then args+=(--features allocations); fi
    cargo build "${args[@]}"
    cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$out/$exe"
    "$out/$exe" "$SX_GRPC_DIR/codec/data" check
done
