#!/usr/bin/env bash
# Run from a pure-protobuf checkout. The second argument reuses a prepared reference.
set -euo pipefail
out=${1:?new absolute output directory}
ref=${2:-"$out/reference"}
export LOCK=${LOCK:-"${TMPDIR:-/tmp}/pure-protobuf-bench.lock"}
export CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
here=$(cd "$(dirname "$0")" && pwd)
source_rev=81f6bf09dc4cdba57555f91159168395e1c0cc71
shipping_rev=3d7b081a2875b8d0c5a945ed710df6961032a6d3
[[ $out == /* && ! -e $out && $ref == /* && $LOCK == /* ]]
mkdir -p "$out/bin"
if [[ -z ${2:-} ]]; then
    git clone --quiet --local --no-checkout . "$out/ref-tree"
    git -C "$out/ref-tree" switch --quiet --detach "$shipping_rev"
    (cd "$out/ref-tree" && BUILD_ONLY=1 flock -s "$LOCK" bash bench/kernel.sh "$ref" 94a5e8b8)
    python3 -B - "$ref" <<'TABLE'
from pathlib import Path
import re, sys
ref = Path(sys.argv[1])
source = (ref / "protos/batch.u.pb.rs").read_text()
(table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
(ref / "table").write_bytes(table.encode())
TABLE
fi
[[ $(head -1 "$ref/versions.txt") == "$shipping_rev" ]]
[[ $(tail -1 "$ref/versions.txt") == 94a5e8b813bac9bb33f4ffdcc0e353599e367a85 ]]
git diff --exit-code "$source_rev" "$shipping_rev" -- Cargo.toml Cargo.lock build.rs src proto vendor scripts/prepare-rust-out.rs bench/kernel
git clone --quiet --local --no-checkout . "$out/tree"
git -C "$out/tree" switch --quiet --detach "$source_rev"
cd "$out/tree"
export BATCH_RS="$ref/adjusted-current/generated.rs" RECORDS="$ref/adjusted-current/records"
build() {
    local role=$1 suffix log
    (
        flock -s 9
        touch src/runtime/canonical.rs
        for suffix in '' ${2:+"-alloc"}; do
            log="$out/$role$suffix.log"
            cargo build --locked --release -j2 --bins --features "records${suffix:+,count}" \
                --manifest-path bench/kernel/Cargo.toml > "$log" 2>&1 || { tail -40 "$log"; exit 1; }
            if [[ -z $suffix ]]; then grep -F "Compiling pbrs " "$log" | grep -F "($out/tree)"; fi
            grep "Compiling kernel-bench" "$log"
            cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/bin/$role$suffix"
        done
    ) 9>"$LOCK"
    nm -SC --size-sort "$out/bin/$role" | grep -E '::Batch>::(single|values|labels)$| kernel_bench::scan$'
}
measure() {
    local phase=$1
    flock "$LOCK" taskset -c 3 python3 -B "$here/screen.py" "$out" "$ref" "$out/bin" "$@" > "$out/$phase.log"
    python3 -B "$here/paired.py" "$out" "$phase" > "$out/$phase-paired.csv"
}
build before allocate
bash "$here/size.sh" "$out/before-size"
variants=(verified frame absent-verified frame-header frame-header-probe verified-header-probe frame-header-probe-absent)
for role in "${variants[@]}"; do
    git apply --no-index "$here/patches/$role.patch"
    build "$role"
    git apply -R --no-index "$here/patches/$role.patch"
done
measure screen "${variants[@]}"
git apply --no-index "$here/candidate.patch"
build chosen allocate
bash "$here/size.sh" "$out/chosen-size"
measure control chosen
git apply -R --no-index "$here/candidate.patch"
for role in empty-last inline-header; do
    git apply --no-index "$here/second/$role.patch"
    build "$role" allocate
    bash "$here/size.sh" "$out/$role-size"
    git apply -R --no-index "$here/second/$role.patch"
done
measure repeat chosen empty-last inline-header
python3 -B "$here/disasm.py" "$out/bin" "$ref" > "$out/codegen.txt"
for key in screen control alloc repeat repeat-alloc; do
    gzip -9n "$out/$key.csv"
done
