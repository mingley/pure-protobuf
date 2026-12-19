#!/usr/bin/env bash
# Run from the repository root. All generated files and patch applications
# belong to a fresh output directory, never the running checkout.
set -euo pipefail
out=${1:?new absolute output directory}
protobuf=${2:?path to a clean protobuf 35.1 checkout}
fast=${3:-}
[[ $out == /* && ! -e $out && $protobuf == /* ]]
data=$(cd "$(dirname "$0")" && pwd)
rev=6d02173e8429da98837f8d8410b2c161e6b2b9ea
src=$out/source
kernel=$src/bench/kernel
mkdir -p "$src" "$out/generated"
git archive "$rev" Cargo.toml Cargo.lock README.md src build.rs bench/kernel \
    scripts/prepare-rust-out.rs vendor/google/SHA | tar -x -C "$src"
[[ $(git -C "$protobuf" rev-parse HEAD) == "$(cat "$src/vendor/google/SHA")" ]]
git -C "$protobuf" diff --quiet HEAD --
[[ $(protoc --version) == 'libprotoc 35.1' ]]
export CARGO_INCREMENTAL=0
# Add a parent for the child-transfer test. The Batch schema and the C
# mini descriptor are the same for both generated Rust executables.
cp "$data"/{driver.rs,ownership.rs,heap.rs,peer-owners.c} "$kernel/"
printf '\nmessage Holder { repeated Batch children = 1; }\n' >> "$kernel/batch.proto"
protoc -I"$kernel" --rust_out="$out/generated" \
    --rust_opt=experimental-codegen=enabled,kernel=upb batch.proto
rustc --edition=2021 "$src/scripts/prepare-rust-out.rs" -o "$out/prepare"
"$out/prepare" "$out/generated"
export BATCH_RS="$out/generated/generated.rs"
python3 -B - "$out" <<'PY'
from pathlib import Path
import re, sys
out = Path(sys.argv[1])
source = (out / "generated/batch.u.pb.rs").read_text()
(table,) = re.findall(r'\bBatch_msg_init\.0\s*=\s*[^;]*?build_mini_table\("([^"\\]+)"\)', source)
(out / "table").write_bytes(table.encode())
PY

if [[ -z $fast ]]; then
    cmake -S "$kernel" -B "$out/fast" -DCMAKE_C_COMPILER=gcc \
        -DCMAKE_BUILD_TYPE=Release -Dprotobuf_SOURCE_DIR="$protobuf"
    cmake --build "$out/fast" --target fast --parallel "${CARGO_BUILD_JOBS:-1}"
    fast="$out/fast/libfast.a"
fi
[[ $fast == /* && -s $fast ]]
for suffix in '' '-heap'; do
    gcc -std=c11 -O3 -DNDEBUG -DUPB_ENABLE_FASTTABLE ${suffix:+-DTRACE} \
        -I"$protobuf" -I"$protobuf/upb/reflection/cmake" -I"$protobuf/third_party/utf8_range" \
        "$kernel/peer-owners.c" "$fast" -lm -o "$out/upb$suffix"
done

for role in base compact; do
    if [[ $role == compact ]]; then
        patch --batch --fuzz=0 -d "$src" -p1 < "$data/mixed.patch"
    fi
    export CARGO_TARGET_DIR="$out/target-$role"
    for suffix in '' '-heap'; do
        cargo build --release --locked --manifest-path "$kernel/Cargo.toml" \
            --bin kernel-bench ${suffix:+--features=count}
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$role$suffix"
    done
done
{
    echo "$rev"
    git -C "$protobuf" rev-parse HEAD
    protoc --version
    rustc -Vv
    gcc --version | head -1
    sha256sum "$fast" "$data"/{mixed.patch,driver.rs,heap.rs,ownership.rs,peer-owners.c}
    sha256sum "$data"/{build.sh,verify.sh,screen.py,report.py}
    cd "$out"
    sha256sum table generated/batch.u.pb.rs {upb,base,compact}{,-heap}
} > "$out/versions.txt"
