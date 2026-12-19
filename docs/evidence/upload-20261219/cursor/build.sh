#!/usr/bin/env bash
set -euo pipefail
out=${1:?absolute output directory}
ref=${2:?absolute bench/kernel.sh reference directory}
role=${3:?before or cursor}
: "${CARGO_TARGET_DIR:?shared release build directory}"
: "${LOCK:?shared benchmark lock path}"
export BATCH_RS="$ref/adjusted-current/generated.rs" RECORDS="$ref/adjusted-current/records"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
cd "$out/tree"
(
    flock -s 9
    touch src/runtime/decode/strings.rs
    for suffix in '' -alloc; do
        log="$out/$role$suffix.log"
        cargo build --locked --release -j1 --bins --features "records${suffix:+,count}" \
            --manifest-path bench/kernel/Cargo.toml > "$log" 2>&1 || { tail -40 "$log"; exit 1; }
        if [[ -z $suffix ]]; then
            grep -F "Compiling pbrs " "$log" | grep -F "($out/tree)"
        fi
        grep "Compiling kernel-bench" "$log"
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$role$suffix"
    done
) 9>"$LOCK"
sha256sum "$out/$role" "$out/$role-alloc"
objdump -dC --no-show-raw-insn "$out/$role" | sed -n '/^[0-9a-f]* <<pbrs::runtime::decode::strings::PendingRuns>::resume>:$/,/^$/p' > "$out/$role.s"
nm -SC --size-sort "$out/$role" | grep -E '::PendingRuns>::resume$| kernel_bench::scan$'
