#!/usr/bin/env bash
# Run inside a fresh directory created by reflection-child/prepare.sh.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
base=4d8bc571d300c53b23dcc8f1ed650536e000b0d9
python3 -B "$study/../reflection-fixed-tail/trials.py" complete > complete.patch
test ! -e original.rs
cp probe/src/main.rs original.rs
python3 -B - <<'PY'
from pathlib import Path

src = Path("original.rs").read_text()
needle = "        let wire = std::fs::read("
assert src.count(needle) == 1
Path("filter.rs").write_text(src.replace(needle, """        if args.get(3).is_some_and(|name| name != case) {
            continue;
        }
""" + needle))
clock = src.index('#[cfg(not(feature = "measure-alloc"))]\nfn clock()')
Path("probe/src/shared.rs").write_text(src[:src.index("fn main()")] + src[clock:])
PY
cp "$study/minimal.rs" minimal.rs
export CARGO_INCREMENTAL=0
for side in base trial; do
    git -C "$repo" archive "$base" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C probe/pbrs-0.2.4
    if [[ $side == trial ]]; then
        patch -p1 -d probe/pbrs-0.2.4 < complete.patch
    fi
    touch probe/pbrs-0.2.4/src/dynamic.rs
    for debug in 1 0; do
        export CARGO_TARGET_DIR="$PWD/target-$debug" CARGO_PROFILE_RELEASE_DEBUG=$debug
        for client in original filter minimal; do
            cp "$client.rs" probe/src/main.rs
            for kind in time alloc; do
                flags=()
                target="$client-$side.$debug"
                if [[ $kind == alloc ]]; then
                    flags=(--features measure-alloc)
                    target+=.alloc
                fi
                cargo build --offline --release --locked --manifest-path probe/Cargo.toml "${flags[@]}"
                cp "$CARGO_TARGET_DIR/release/reflection-screen" "$target"
            done
        done
    done
done
