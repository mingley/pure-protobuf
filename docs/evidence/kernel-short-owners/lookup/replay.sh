#!/usr/bin/env bash
# Run from the repository root on Linux. Use a fresh absolute output path.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?new absolute output directory}
[[ "$out" = /* && ! -e "$out" ]]
trial=${2:-payload}
[[ "$trial" == payload || "$trial" == one ]]
base=c573ed65599a31fe68bf7a85fb099ca97690c4be
peer=7ed3614735afb75a1275e1624f43036d51041bf5
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
mkdir -p "$out"/{tree,bin,results}
exec 9>"${PBRS_BENCH_LOCK:-$out/bench.lock}"
flock -s 9
if [[ -z ${LOOKUP_REF:-} ]]; then
    git worktree add --detach "$out/reference-source" "$base"
    ref="$out/reference"
    (cd "$out/reference-source" && BUILD_ONLY=1 bash bench/kernel.sh "$ref")
    python3 -B - "$ref" <<'PY'
from pathlib import Path
import re, sys
ref = Path(sys.argv[1])
(table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', (ref / "protos/batch.u.pb.rs").read_text())
(ref / "table").write_bytes(table.encode())
PY
else
    ref=$(realpath "$LOOKUP_REF")
fi
source_rev=$(head -1 "$ref/versions.txt")
[[ "$source_rev" == "$peer" || "$source_rev" == "$base" ]]
(
    cd "$ref"
    grep -E '  (records.pb|table|adjusted-current/)' "$here/peers.sha256" | sha256sum --quiet -c - >&2
    sha256sum records.pb table upb upb-alloc upb-fast upb-fast-alloc google records-google
    find adjusted-current -type f -name '*.rs' -print0 | sort -z | xargs -0 sha256sum
) > "$out/results/peers.sha256"
export BATCH_RS="$ref/adjusted-current/generated.rs" RECORDS="$ref/adjusted-current/records"
export CARGO_TARGET_DIR="$out/target"
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    bench/kernel bench/corpora/payloads | tar -xf - -C "$out/tree"
(
    cd "$out/tree"
    sha256sum --quiet -c "$here/fixtures.sha256"
    for role in base lookup "$trial"; do
        # The single-field variant starts from the original source.
        if [[ "$role" == one ]]; then
            gzip -dc "$here/lookup.patch.gz" | patch -s -R -p1
        fi
        if [[ "$role" != base ]]; then
            gzip -dc "$here/$role.patch.gz" | patch -s -p1
        fi
        sed -n "s|  $role/|  |p" "$here/sources.sha256" | sha256sum --quiet -c -
        touch src/runtime/canonical.rs src/runtime/layout/owned.rs
        for suffix in '' -alloc; do
            cargo build --locked --release --bins --features "records${suffix:+,count}" \
                --manifest-path bench/kernel/Cargo.toml
            cp "$CARGO_TARGET_DIR/release/records" "$out/bin/records-$role$suffix"
            cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/bin/$role$suffix"
        done
    done
)
(cd "$out/bin" && sha256sum *) > "$out/results/rust.sha256"
flock -u 9
flock -x 9
(cd "$ref" && sha256sum --quiet -c "$out/results/peers.sha256")
(cd "$out/bin" && sha256sum --quiet -c "$out/results/rust.sha256")
taskset -c 3 python3 -B "$here/measure.py" "$out" "$ref" "$out/results" "$trial"
python3 -B "$here/report.py" "$out/results/screen" > "$out/results/screen/paired.csv"
