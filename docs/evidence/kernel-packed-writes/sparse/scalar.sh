#!/usr/bin/env bash
# Extend the packed-message probe with ordinary proto3 scalar fields.
set -euo pipefail
source_dir=docs/evidence/kernel-packed
scratch=${1:?packed probe path}
baseline=${2:?baseline source}
candidate=${3:?new writer}
s="$scratch/scalar"
mkdir -p "$s"/{base,final,data}
cp -r "$scratch/probe" "$s/"
cp "$scratch/frames.py" "$s/"
sed -i 's@path="../arm"@path="../../arm"@' "$s/probe/Cargo.toml"
python3 -B - "$s" <<'PY'
from pathlib import Path
import sys

s = Path(sys.argv[1])
fields = [f"  uint32 id_{i} = {i};" for i in range(1, 65)]
(s / "packed.proto").write_text("\n".join(['syntax = "proto3";', "message Batch {", *fields, "}"]))


def tag(i):
    n = i * 8
    return bytes([n] if n < 128 else [128 | (n & 127), n >> 7])


for name, ids in dict(empty=[], first=[1], last=[64], alternate=range(2, 65, 2), all=range(1, 65)).items():
    (s / "data" / name).write_bytes(b"".join(tag(i) + bytes([i]) for i in ids))
PY
protoc -I"$s" --rust_out="$s/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$s/probe/src/packed.u.pb.rs" | tr -d '\n' >"$s/desc"
for input in "$s/data/"*; do "$scratch/peer" "$s/desc" "$input" 0; done
cp "$source_dir/probe.rs" "$s/probe/src/main.rs"
export PYTHONPATH="$s:$source_dir" CARGO_TARGET_DIR="$scratch/target" CARGO_BUILD_JOBS=1
for role in base final; do
    if [[ $role == base ]]; then
        git show "$baseline:src/runtime/encode.rs" >"$scratch/arm/src/runtime/encode.rs"
    else
        cp "$candidate" "$scratch/arm/src/runtime/encode.rs"
    fi
    for name in time count; do
        flags=()
        if [[ $name = count ]]; then flags=(--features meter); fi
        cargo build --release --locked --offline --manifest-path "$s/probe/Cargo.toml" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$s/$role/$name"
    done
    python3 -B - "$s" "$role" >"$s/$role.jsonl" <<'PY'
from pathlib import Path
import instructions
import sys

s = Path(sys.argv[1])
instructions.PROFILE = sorted(p.name for p in (s / "data").iterdir())
instructions.collect(s, sys.argv[2])
PY
done
